//! The `Content-Security-Policy` of a page, opened for the script that loads the page anew.
//!
//! A site with a strict policy is the one that needs to be looked at before it is deployed. Its policy names the scripts that may run, and the script of the
//! preview is none of them. So the answer of a preview, and no other, names it by its hash: `script-src 'self'` becomes `script-src 'self' 'sha256-...'`. The
//! script asks the preview for news, which `connect-src` has to allow. Every other word of the policy stays, so a script of the site that a server would
//! stop is stopped here as well.

use std::collections::BTreeSet;

/// What of a policy stops the reload.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stop {
    /// It does not let the script run. The preview adds the hash of the script.
    Script,
    /// It does not let the page ask its own site. The preview adds `'self'`.
    Connect,
    /// The page is in a sandbox without scripts or without an address of its own. The preview changes nothing here.
    Sandbox,
    /// The page has a policy in a `<meta>` tag ([`is_in_page`]). The preview changes nothing in a page.
    Page,
}

/// The sentence for the terminal about everything that stops the reload at one page.
#[must_use]
pub fn sentence(stops: &BTreeSet<Stop>) -> String {
    let added: Vec<&str> = stops
        .iter()
        .filter_map(|stop| match stop {
            Stop::Script => Some("the hash of its script to script-src"),
            Stop::Connect => Some("'self' to connect-src"),
            Stop::Sandbox | Stop::Page => None,
        })
        .collect();
    if stops.contains(&Stop::Page) {
        return "A page has a Content-Security-Policy in a <meta> tag, which the preview does not change. When the page does not reload by itself, reload it by hand.".to_string();
    }
    if stops.contains(&Stop::Sandbox) {
        return "The Content-Security-Policy of a page puts it into a sandbox, so it cannot reload by itself: reload it by hand.".to_string();
    }
    let there = if stops.contains(&Stop::Connect) { ", and there the page cannot send requests to its own site" } else { "" };
    format!("The Content-Security-Policy of a page would stop the reload. The preview adds {}; your servers send the policy as you wrote it{there}.", added.join(" and "))
}

/// The value of the header as the preview sends it, with what would have stopped the reload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Opened {
    pub value: String,
    pub stops: BTreeSet<Stop>,
}

/// Opens the policies in `value` (a header can hold several, with commas between them, and each has to agree) for the script with this `hash`
/// (`'sha256-...'`, with its quotes).
#[must_use]
pub fn open(value: &str, hash: &str) -> Opened {
    let mut stops = BTreeSet::new();
    let policies: Vec<String> = value.split(',').map(|policy| open_one(policy, hash, &mut stops)).collect();
    if stops.is_empty() || stops.contains(&Stop::Sandbox) {
        return Opened { value: value.to_string(), stops };
    }
    Opened { value: policies.join(", "), stops }
}

/// Whether a page brings a policy of its own: `<meta http-equiv="Content-Security-Policy" content="script-src 'self'">`. What the policy says is not looked at.
#[must_use]
pub fn is_in_page(page: &[u8]) -> bool {
    let page = String::from_utf8_lossy(page).to_ascii_lowercase();
    page.split("<meta").skip(1).any(|rest| {
        let tag = rest.split('>').next().unwrap_or(rest);
        tag.contains("http-equiv") && tag.contains("content-security-policy")
    })
}

fn open_one(policy: &str, hash: &str, stops: &mut BTreeSet<Stop>) -> String {
    let mut directives: Vec<Directive> = policy.split(';').filter_map(Directive::read).collect();
    let sandbox = directives.iter().find(|directive| directive.name == "sandbox");
    if sandbox.is_some_and(|sandbox| !(sandbox.has("allow-scripts") && sandbox.has("allow-same-origin"))) {
        stops.insert(Stop::Sandbox);
    }
    if add(&mut directives, &["script-src-elem", "script-src", "default-src"], "script-src", hash, runs_inline) {
        stops.insert(Stop::Script);
    }
    if add(&mut directives, &["connect-src", "default-src"], "connect-src", "'self'", asks_itself) {
        stops.insert(Stop::Connect);
    }
    directives.iter().map(Directive::text).collect::<Vec<String>>().join("; ")
}

/// Adds `word` where the policy decides, unless the directive there `allows` it already or there is none. The first name in `names` that the policy has
/// decides; when that is `default-src`, `own` is made with the same words, so that nothing else gets another rule. Gives whether it was added.
fn add(directives: &mut Vec<Directive>, names: &[&str], own: &str, word: &str, allows: fn(&Directive) -> bool) -> bool {
    // Of two directives with one name the first counts, for a browser too.
    let Some(at) = names.iter().find_map(|name| directives.iter().position(|directive| directive.name == *name)) else { return false };
    if allows(&directives[at]) {
        return false;
    }
    if directives[at].name == "default-src" {
        let words = directives[at].words.clone();
        directives.push(Directive { name: own.to_string(), words });
        let last = directives.len() - 1;
        directives[last].take(word);
    } else {
        directives[at].take(word);
    }
    true
}

/// Whether a script that stands in the page runs: `'unsafe-inline'` lets it, and counts only when no nonce, no hash and no `'strict-dynamic'` is beside it.
fn runs_inline(directive: &Directive) -> bool {
    let is_named = |word: &String| {
        let word = word.to_ascii_lowercase();
        word == "'strict-dynamic'" || ["'nonce-", "'sha256-", "'sha384-", "'sha512-"].iter().any(|start| word.starts_with(start))
    };
    directive.has("'unsafe-inline'") && !directive.words.iter().any(is_named)
}

/// Whether the page may ask the address that it came from, which is plain `http` in a preview.
fn asks_itself(directive: &Directive) -> bool {
    ["*", "'self'", "http:"].iter().any(|word| directive.has(word))
}

/// `script-src 'self' https://cdn.example.org`.
struct Directive {
    /// In lower case, as a browser compares it.
    name: String,
    words: Vec<String>,
}

impl Directive {
    fn read(text: &str) -> Option<Directive> {
        let mut words = text.split_ascii_whitespace();
        let name = words.next()?.to_ascii_lowercase();
        Some(Directive { name, words: words.map(str::to_string).collect() })
    }

    fn has(&self, word: &str) -> bool {
        self.words.iter().any(|known| known.eq_ignore_ascii_case(word))
    }

    /// `'none'` means nothing beside another word, and a browser complains about it.
    fn take(&mut self, word: &str) {
        self.words.retain(|known| !known.eq_ignore_ascii_case("'none'"));
        self.words.push(word.to_string());
    }

    fn text(&self) -> String {
        std::iter::once(&self.name).chain(&self.words).map(String::as_str).collect::<Vec<&str>>().join(" ")
    }
}

#[cfg(test)]
#[path = "policy_test.rs"]
mod tests;
