//! The browser check of a site (azproxy-php DESIGN 5.10): a small script that the packager puts into every HTML page of a `.sdt`.
//! A browser without the features of the baseline gets one bar at the top of the page, in the page's language (English and
//! German), with an Update link and a close button. The page stays usable; a closed bar stays closed (`localStorage`, per site)
//! until the baseline changes.
//!
//! - The baseline is here and only here: [`FEATURES`]. The PHP-wasm client runtime asks for the same list.
//! - Features, not the user agent: each feature is an ES5 expression (WebAssembly modules of a few bytes checked with
//!   `WebAssembly.validate`, built-ins, `navigator` properties). The script itself is ES5, so an old browser can run it; it has
//!   no `eval` and no inline style or script, so a strict CSP lets it run (same origin, with its hash in `script-src`).
//! - The packager injects; the proxy serves the bytes as they are.
//!
//! The same file holds the busy banner (DESIGN 4.11): a yellow bar for a query that waits in the relay's burst queue. It shows
//! only after a query has waited 1 s ("Busy, one moment …"), counts down a Retry-After with a retry button, and goes away by
//! itself when the answer arrives. The PHP-wasm runtime and the 503 page of the relay drive it through `window.__azlBusy`
//! (`wait(id)`, `done(id)`, `busy(seconds, retry)`). `[package] busy_banner = false` leaves it out.
//!
//! `sdt.toml`: the check is on for every site; `[package] browser_check = false` turns it off. `browser_baseline = ["es2020",
//! ...]` names the features; without it the list is [`server_baseline`]. `azproxy package REPO` writes the list of the mode of
//! the site ([`server_baseline`], [`client_baseline`]). Both keys are read from the folder's `sdt.toml` only: the packager
//! takes them out of the `sdt.toml` that goes into the `.sdt` ([`strip_author_keys`]), so no reader of a `.sdt` meets them.

use azul_crypto::hash::sha256_parts;

use crate::text::{base64_std, hex};

/// The version of the baseline: a closed bar comes back when it changes.
pub const BASELINE_VERSION: u32 = 1;

/// The page that the Update link opens.
pub const UPDATE_URL: &str = "https://azlin.io/docs/browsers";

/// One feature of the baseline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Feature {
    pub name: &'static str,
    /// An ES5 expression that is true when the browser has the feature. `w(bytes)` validates a WebAssembly module.
    pub probe: &'static str,
    /// In the baseline of a site whose PHP runs in the browser ([`client_baseline`]).
    pub client: bool,
}

/// The features (the one list; the client runtime of PHP-wasm reads it too).
pub static FEATURES: [Feature; 8] = [
    Feature { name: "es2020", probe: "typeof BigInt==='function'&&typeof Promise.allSettled==='function'&&typeof globalThis==='object'&&typeof String.prototype.matchAll==='function'", client: true },
    Feature { name: "service-worker", probe: "'serviceWorker' in navigator", client: true },
    Feature { name: "wasm", probe: "typeof WebAssembly==='object'&&typeof WebAssembly.validate==='function'", client: true },
    // memory.copy in a function of a module with one memory.
    Feature { name: "wasm-bulk-memory", probe: "w([0,97,115,109,1,0,0,0,1,4,1,96,0,0,3,2,1,0,5,3,1,0,1,10,14,1,12,0,65,0,65,0,65,0,252,10,0,0,11])", client: true },
    // i8x16.splat and i8x16.popcnt, returning a v128.
    Feature { name: "wasm-simd", probe: "w([0,97,115,109,1,0,0,0,1,5,1,96,0,1,123,3,2,1,0,10,10,1,8,0,65,0,253,15,253,98,11])", client: true },
    // try_table (exnref exception handling) with no catch clause.
    Feature { name: "wasm-exnref", probe: "w([0,97,115,109,1,0,0,0,1,4,1,96,0,0,3,2,1,0,10,8,1,6,0,31,64,0,11,11])", client: true },
    Feature {
        name: "wasm-threads",
        probe: "typeof SharedArrayBuffer==='function'&&(function(){try{new WebAssembly.Memory({initial:1,maximum:1,shared:true});return true}catch(e){return false}})()",
        client: false,
    },
    Feature { name: "passkeys", probe: "typeof PublicKeyCredential==='function'", client: false },
];

/// The baseline of a site whose code runs on the server: the pages and their scripts.
#[must_use]
pub fn server_baseline() -> Vec<&'static str> {
    vec!["es2020"]
}

/// The baseline of a site whose PHP runs in the browser (PHP-wasm, the relay and the service worker).
#[must_use]
pub fn client_baseline() -> Vec<&'static str> {
    FEATURES.iter().filter(|feature| feature.client).map(|feature| feature.name).collect()
}

/// The feature of a name, for the check of `browser_baseline`.
#[must_use]
pub fn feature(name: &str) -> Option<&'static Feature> {
    FEATURES.iter().find(|feature| feature.name == name)
}

/// The busy banner (ES5). It waits [`BUSY_AFTER_MS`] before it shows, so a short wait stays invisible.
pub const BUSY_AFTER_MS: u32 = 1_000;

static BUSY: &str = r##"(function(){"use strict";
var w=window,d=document,B="azl-busy",pending={},count=0,timer=null,tick=null;
function de(){var l=((d.documentElement&&d.documentElement.lang)||navigator.language||"").toLowerCase();return l.indexOf("de")===0}
function bar(){var b=d.getElementById(B);if(b)return b;b=d.createElement("div");b.id=B;b.setAttribute("role","status");b.setAttribute("aria-live","polite");
var s=b.style;s.position="relative";s.zIndex="2147483647";s.margin="0";s.padding="8px 12px";s.background="#ffe066";s.color="#3d2e00";s.font="14px/1.4 sans-serif";s.borderBottom="1px solid #e0b800";
if(d.body)d.body.insertBefore(b,d.body.firstChild);return b}
function say(text){var b=bar();while(b.firstChild)b.removeChild(b.firstChild);b.appendChild(d.createTextNode(text));return b}
function hide(){if(timer!==null){clearTimeout(timer);timer=null}if(tick!==null){clearInterval(tick);tick=null}var b=d.getElementById(B);if(b&&b.parentNode)b.parentNode.removeChild(b)}
function wait(id){if(pending[id])return;pending[id]=1;count++;if(timer===null&&tick===null)timer=setTimeout(function(){timer=null;if(count>0)say(de()?"Gerade ausgelastet, einen Moment bitte \u2026":"Busy, one moment \u2026")},MS)}
function done(id){if(!pending[id])return;delete pending[id];count--;if(count<=0){count=0;hide()}}
function busy(seconds,retry){var left=Math.max(1,Math.min(300,seconds|0));if(timer!==null){clearTimeout(timer);timer=null}if(tick!==null)clearInterval(tick);
function draw(){var b=say(de()?"Bitte versuchen Sie es in "+left+" s erneut. ":"Try again in "+left+" s. ");var k=d.createElement("button");k.type="button";k.appendChild(d.createTextNode(de()?"Erneut versuchen":"Retry"));
k.onclick=function(){hide();if(typeof retry==="function")retry();else w.location.reload()};b.appendChild(k)}
draw();tick=setInterval(function(){if(left>1){left--;draw()}else{clearInterval(tick);tick=null}},1000)}
w.__azlBusy={wait:wait,done:done,busy:busy};
})();
"##;

/// The script for a baseline (names from [`FEATURES`]; an unknown name is left out), with the busy banner. ES5, no inline
/// style, no request.
#[must_use]
pub fn script(baseline: &[&str]) -> String {
    script_with(baseline, true)
}

/// The script with the browser check of `baseline` (none for an empty list) and the busy banner when `busy` is set. Empty when
/// there is neither.
#[must_use]
pub fn script_with(baseline: &[&str], busy: bool) -> String {
    let mut out = String::new();
    if busy {
        out.push_str("/* azproxy busy banner: shown after a query waited 1 s in the relay's queue. */\n");
        out.push_str(&BUSY.replace("},MS)}", &format!("}},{BUSY_AFTER_MS})}}")));
    }
    if !baseline.is_empty() {
        out.push_str(&check_part(baseline));
    }
    out
}

fn check_part(baseline: &[&str]) -> String {
    let probes: Vec<&str> = FEATURES.iter().filter(|feature| baseline.contains(&feature.name)).map(|feature| feature.probe).collect();
    let all = if probes.is_empty() { "true".to_string() } else { probes.iter().map(|probe| format!("({probe})")).collect::<Vec<_>>().join("&&") };
    let mut out = String::from("/* azproxy browser check: features, not the user agent. */\n(function(){\"use strict\";\n");
    out.push_str(&format!("var K=\"azl-browser-check\",V=\"{BASELINE_VERSION}\",d=document;\n"));
    out.push_str("try{if(window.localStorage&&localStorage.getItem(K)===V)return}catch(e){}\n");
    out.push_str("function w(b){try{return WebAssembly.validate(new Uint8Array(b))}catch(e){return false}}\n");
    out.push_str(&format!("var ok=false;try{{ok=!!({all})}}catch(e){{ok=false}}\nif(ok)return;\n"));
    out.push_str("function show(){if(d.getElementById(K))return;\n");
    out.push_str("var l=((d.documentElement&&d.documentElement.lang)||navigator.language||\"\").toLowerCase(),de=l.indexOf(\"de\")===0;\n");
    out.push_str("var b=d.createElement(\"div\"),t=d.createElement(\"span\"),a=d.createElement(\"a\"),c=d.createElement(\"button\");\n");
    out.push_str("b.id=K;b.setAttribute(\"role\",\"status\");\n");
    out.push_str("t.appendChild(d.createTextNode(de?\"Ihr Browser ist veraltet. Einige Funktionen funktionieren m\\u00f6glicherweise nicht. \":\"Your browser is out of date. Some features may not work. \"));\n");
    out.push_str(&format!("a.href=\"{UPDATE_URL}\";a.rel=\"noopener noreferrer\";a.appendChild(d.createTextNode(de?\"Aktualisieren\":\"Update\"));\n"));
    out.push_str("c.type=\"button\";c.setAttribute(\"aria-label\",de?\"Schlie\\u00dfen\":\"Close\");c.appendChild(d.createTextNode(\"\\u00d7\"));\n");
    out.push_str("var s=b.style;s.position=\"relative\";s.zIndex=\"2147483647\";s.margin=\"0\";s.padding=\"8px 40px 8px 12px\";s.background=\"#fff3cd\";s.color=\"#3d2e00\";s.font=\"14px/1.4 sans-serif\";s.borderBottom=\"1px solid #e0c36a\";\n");
    out.push_str("a.style.color=\"#3d2e00\";a.style.fontWeight=\"bold\";\n");
    out.push_str("var x=c.style;x.position=\"absolute\";x.right=\"8px\";x.top=\"4px\";x.border=\"0\";x.background=\"transparent\";x.font=\"20px/1 sans-serif\";x.cursor=\"pointer\";x.color=\"#3d2e00\";\n");
    out.push_str("c.onclick=function(){try{localStorage.setItem(K,V)}catch(e){}if(b.parentNode)b.parentNode.removeChild(b)};\n");
    out.push_str("b.appendChild(t);b.appendChild(a);b.appendChild(c);d.body.insertBefore(b,d.body.firstChild)}\n");
    out.push_str("if(d.body)show();else d.addEventListener(\"DOMContentLoaded\",show)})();\n");
    out
}

/// The file name of a script in the package: hash-named, so it is cached for good and a new baseline is a new name.
#[must_use]
pub fn file_name(script: &str) -> String {
    format!("azl-check.{}.js", &hex(&sha256_parts(&[script.as_bytes()]))[..8])
}

/// The hash of the script for SRI and for the CSP: `sha256-BASE64`.
#[must_use]
pub fn hash_source(script: &str) -> String {
    format!("sha256-{}", base64_std(&sha256_parts(&[script.as_bytes()])))
}

/// The tag that goes into a page.
#[must_use]
pub fn tag(script: &str, folder: &str) -> String {
    format!("<script src=\"{folder}{}\" integrity=\"{}\" defer></script>", file_name(script), hash_source(script))
}

/// The position of `needle` in `hay`, ignoring ASCII case.
pub(crate) fn find_ci(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || hay.len() < needle.len() {
        return None;
    }
    hay.windows(needle.len()).position(|window| window.eq_ignore_ascii_case(needle))
}

/// Whether `needle` is in `hay`, letter by letter. An empty one is in nothing.
#[must_use]
pub fn holds(hay: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && hay.windows(needle.len()).any(|window| window == needle)
}

/// `html` with `tag` before `</head>`, or after the `<body ...>` tag when there is no head. `None` when the page has neither, or
/// already holds a browser check.
#[must_use]
pub fn inject(html: &[u8], tag: &str) -> Option<Vec<u8>> {
    insert(html, tag, b"azl-check.")
}

/// `html` with `tag` at the place of [`inject`]; `None` when the page has no such place, or holds `mark` already.
#[must_use]
pub fn insert(html: &[u8], tag: &str, mark: &[u8]) -> Option<Vec<u8>> {
    if find_ci(html, mark).is_some() {
        return None;
    }
    let at = match find_ci(html, b"</head") {
        Some(at) => at,
        None => {
            let body = find_ci(html, b"<body")?;
            body + html[body..].iter().position(|&byte| byte == b'>')? + 1
        }
    };
    let mut out = Vec::with_capacity(html.len() + tag.len());
    out.extend_from_slice(&html[..at]);
    out.extend_from_slice(tag.as_bytes());
    out.extend_from_slice(&html[at..]);
    Some(out)
}

/// A file that the check goes into: an HTML page by its ending.
#[must_use]
pub fn is_page(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.ends_with(".html") || lower.ends_with(".htm")
}

/// What a list of sources of a CSP directive needs for the script of the check (a same-origin file with `integrity`).
fn needs_hash(sources: &[&str]) -> Option<bool> {
    let has = |word: &str| sources.iter().any(|source| source.eq_ignore_ascii_case(word));
    if has("'strict-dynamic'") {
        // 'self' and hosts are ignored next to 'strict-dynamic': only a hash or a nonce lets the file run.
        return Some(true);
    }
    if has("'self'") || has("*") || has("https:") || has("http:") {
        return Some(false);
    }
    if has("'unsafe-inline'") {
        // A hash would turn 'unsafe-inline' off and stop the inline scripts of the site: the check does not run here.
        return None;
    }
    Some(true)
}

/// A Content-Security-Policy that lets the script of the check run: its hash added to `script-src-elem` and `script-src` where
/// they need it, or a `script-src` made from `default-src` when only that restricts scripts. `None` when the policy needs no
/// change, or when a hash would stop the inline scripts of the site (`'unsafe-inline'` without `'self'`).
#[must_use]
pub fn csp_with_hash(policy: &str, hash: &str) -> Option<String> {
    let quoted = format!("'{hash}'");
    let directives: Vec<&str> = policy.split(';').collect();
    let named = |name: &str| directives.iter().position(|directive| directive.split_whitespace().next().is_some_and(|first| first.eq_ignore_ascii_case(name)));
    let sources = |at: usize| -> Vec<&str> { directives[at].split_whitespace().skip(1).collect() };
    let mut parts: Vec<String> = directives.iter().map(|directive| (*directive).to_string()).collect();
    let mut changed = false;
    let mut script_rules = false;
    for name in ["script-src-elem", "script-src"] {
        if let Some(at) = named(name) {
            script_rules = true;
            let list = sources(at);
            if needs_hash(&list) == Some(true) && !list.contains(&quoted.as_str()) {
                parts[at] = format!("{} {quoted}", parts[at].trim_end());
                changed = true;
            }
        }
    }
    if !script_rules {
        let at = named("default-src")?;
        let list = sources(at);
        if needs_hash(&list) == Some(true) {
            let kept: Vec<&str> = list.iter().copied().filter(|source| !source.eq_ignore_ascii_case("'none'")).collect();
            // 'none' stays 'none' for every other script: the hash allows this one file only.
            let start: String = kept.iter().map(|source| format!("{source} ")).collect();
            let lead = if policy.trim_end().ends_with(';') { "" } else { ";" };
            let mut text = policy.trim_end().to_string();
            text.push_str(&format!("{lead} script-src {start}{quoted}"));
            return Some(text);
        }
    }
    changed.then(|| parts.join(";"))
}

/// The keys of `[package]` that only the folder's `sdt.toml` has.
pub static AUTHOR_KEYS: [&str; 3] = ["browser_check", "browser_baseline", "busy_banner"];
/// The keys of `[optimize]` that are for the packager only.
pub static OPTIMIZE_AUTHOR_KEYS: [&str; 2] = ["pictures", "texts"];

/// The text of an `sdt.toml` without the [`AUTHOR_KEYS`] of `[package]` and the [`OPTIMIZE_AUTHOR_KEYS`] of `[optimize]` (a multi-line array value is taken out whole). The other
/// lines stay byte for byte.
#[must_use]
pub fn strip_author_keys(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut author_keys: &[&str] = &[];
    let mut skipping_array = false;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim();
        if skipping_array {
            if trimmed.split('#').next().unwrap_or("").contains(']') {
                skipping_array = false;
            }
            continue;
        }
        if trimmed.starts_with('[') {
            author_keys = match trimmed.trim_start_matches('[').trim_end_matches(']').trim() {
                "package" if !trimmed.starts_with("[[") => &AUTHOR_KEYS,
                "optimize" if !trimmed.starts_with("[[") => &OPTIMIZE_AUTHOR_KEYS,
                _ => &[],
            };
        }
        if !author_keys.is_empty() {
            let key = trimmed.split('=').next().unwrap_or("").trim();
            if trimmed.contains('=') && author_keys.contains(&key) {
                let value = trimmed.split_once('=').map_or("", |(_, value)| value).split('#').next().unwrap_or("").trim();
                if value.starts_with('[') && !value.contains(']') {
                    skipping_array = true;
                }
                continue;
            }
        }
        out.push_str(line);
    }
    out
}

#[cfg(test)]
#[path = "browser_check_test.rs"]
mod tests;
