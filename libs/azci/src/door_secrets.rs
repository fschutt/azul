//! The secrets of a job as its door knows them (`door.rs`).
//!
//! A secret that may go to a host does not enter the job: the job gets a stand-in of the same shape, a new one for each run, and the door puts the
//! value into the headers of a request to that host. Everywhere else the stand-in is worth nothing, and a request that carries it is stopped.
//!
//! A secret that a program has to hold itself is in the job, and its steps have no network. What a later step sends, and what leaves the job as a
//! file, is searched for it: as it is, in base64, in hex, with line breaks in between. A program that encrypts it first is not found out:
//! nothing that reads the bytes from outside can do that.

use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, Read},
};

use azlin_secrets::Zeroizing;
use azul_crypto::{rng::OsRng, Rng};

use crate::{azci_json, cache_goprog::{base64_decode, base64_encode}, secrets::Values, step_read::{self, Stands}};

/// A stand-in has at least so many characters that nobody guesses.
const FEWEST_RANDOM: usize = 16;
/// A shorter value is in too many texts that have nothing to do with it: it is blanked in the log and not searched for.
const SHORTEST_SEARCHED: usize = 8;
/// A line of a longer value (the body of a key in PEM) is searched for by itself, when it looks like nothing else: it has small letters, capital
/// letters and digits. `"type": "service_account",` is in many files.
const SHORTEST_LINE: usize = 32;
/// How much is looked at in one go, and how much of it waits for what comes next.
const WINDOW: usize = 192 * 1024;
const HELD_BACK: usize = 64 * 1024;

/// Beginnings by which a program tells the kind of a token. They are no secret, and the stand-in keeps them.
static KINDS: [&str; 24] = [
    "github_pat_", "ghp_", "gho_", "ghs_", "ghu_", "ghr_", "npm_", "glpat-", "dckr_pat_", "pypi-", "sk_live_", "sk_test_", "rk_live_", "sk-ant-", "sk-", "xoxb-", "xoxp-", "hf_", "shpat_", "AKIA", "ASIA", "Bearer ", "Basic ", "token ",
];

/// The stand-in for a value: letters for letters, digits for digits, everything else as it is. The host of an address stays, so that a program
/// which gets an address goes to its host.
pub fn stand_in(value: &str) -> Result<String, String> {
    let kind = KINDS.iter().find(|kind| value.starts_with(**kind)).map_or(0, |kind| kind.len());
    // `https://name:password@host/path`: from the end of the name of the host on, and in front of it
    let host = value.find("://").filter(|at| *at <= 12).map(|at| {
        let front = at + 3;
        let end = value[front..].find(['/', '?', '#']).map_or(value.len(), |end| front + end);
        let start = value[front..end].rfind('@').map_or(front, |at| front + at + 1);
        (front, start, end)
    });
    let kept = |at: usize| at < kind || host.is_some_and(|(front, start, end)| at < front || (start..end).contains(&at));
    let mut out = String::with_capacity(value.len() + FEWEST_RANDOM);
    let mut made = 0;
    for (at, c) in value.char_indices() {
        let alphabet: &[u8] = match c {
            _ if kept(at) => b"",
            'a'..='z' => b"abcdefghijklmnopqrstuvwxyz",
            'A'..='Z' => b"ABCDEFGHIJKLMNOPQRSTUVWXYZ",
            '0'..='9' => b"0123456789",
            // a letter of another alphabet is as secret as one of this
            _ if c.is_alphanumeric() => b"abcdefghijklmnopqrstuvwxyz",
            _ => b"",
        };
        if alphabet.is_empty() {
            out.push(c);
        } else {
            out.push(one_of(alphabet)?);
            made += 1;
        }
    }
    // the stand-in of a short value would be in texts that mean something else
    for _ in made..FEWEST_RANDOM {
        out.push(one_of(b"abcdefghijklmnopqrstuvwxyz")?);
    }
    Ok(out)
}

fn one_of(alphabet: &[u8]) -> Result<char, String> {
    let most = 256 - 256 % alphabet.len();
    loop {
        let mut byte = [0u8; 1];
        OsRng.fill(&mut byte).map_err(|_| "no random numbers for a stand-in".to_string())?;
        if usize::from(byte[0]) < most {
            return Ok(char::from(alphabet[usize::from(byte[0]) % alphabet.len()]));
        }
    }
}

/// A new secret word of this run, `front` and 36 letters and digits.
pub fn word(front: &str) -> Result<String, String> {
    let mut out = front.to_string();
    for _ in 0..36 {
        out.push(one_of(b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789")?);
    }
    Ok(out)
}

/// A secret that the job knows by its stand-in only.
struct Held {
    name: String,
    value: Zeroizing<String>,
    stand_in: String,
    hosts: Vec<String>,
}

/// Why a request does not leave: the secret, and what is wrong.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stop {
    pub secret: String,
    pub why: String,
}

/// All secrets of a job.
pub struct Vault {
    held: Vec<Held>,
    /// The names of those that are in the job with their value.
    in_job: BTreeSet<String>,
    /// Those of them that the owner gave to the job in `azci.json`: a step that reads one has no network at all.
    sealed: BTreeSet<String>,
    finder: Finder,
    /// The values as they look in the name of a host. A stand-in in small letters is no stand-in any more, and worth nothing.
    names: Finder,
    /// Those that the job holds, for what leaves it as a file: a stand-in there is worth nothing to anybody.
    inside: Finder,
    /// The values that the job has a stand-in for, for the answers of the hosts that get them.
    outside: Finder,
    /// The stand-ins, for the files that at GitHub hold the value.
    places: Finder,
    /// Those that are a login at GitHub: by the form of the value, or because they may go there.
    logins: BTreeSet<String>,
}

/// How the tokens of GitHub begin.
static TOKENS_OF_GITHUB: [&str; 6] = ["ghp_", "github_pat_", "gho_", "ghu_", "ghs_", "ghr_"];

/// The head of a request as the door sends it on.
#[derive(Debug, PartialEq, Eq)]
pub struct Outgoing {
    pub target: String,
    pub headers: Vec<(String, String)>,
    /// The names of the secrets that went in.
    pub used: Vec<String>,
}

/// The headers by which a host knows who asks. A host keeps other ones for whoever has an account there to read (`Idempotency-Key`,
/// `x-amz-meta-*`), so a value goes into these only.
static LOGINS: [&str; 30] = [
    "authorization", "cookie", "x-api-key", "api-key", "apikey", "x-apikey", "x-api-token", "x-auth-token", "x-auth-key", "x-access-token", "x-token", "token", "private-token", "job-token", "deploy-token", "x-vault-token",
    "x-nuget-apikey", "x-gitea-token", "x-forgejo-token", "dd-api-key", "dd-application-key", "fastly-key", "circle-token", "x-jfrog-art-api", "x-goog-api-key", "x-shopify-access-token", "x-figma-token", "xi-api-key",
    "x-rapidapi-key", "x-sentry-auth",
];

fn takes_a_secret(header: &str) -> bool {
    LOGINS.iter().any(|name| header.eq_ignore_ascii_case(name))
}

impl Vault {
    /// Splits the secrets of a job: `stand_ins` are those that may only go to hosts, `sealed` those that a program of the job has to hold. The
    /// second part is what the job gets.
    pub fn new(values: &Values, stand_ins: &BTreeMap<String, Vec<String>>, sealed: BTreeSet<String>) -> Result<(Vault, Values), String> {
        Vault::with(values, stand_ins, sealed, &BTreeSet::new())
    }

    /// [`Vault::new`] without a search for the secrets in `words`: their values are ordinary words of the repository, and a search for one would
    /// stop what has nothing to do with it.
    pub fn with(values: &Values, stand_ins: &BTreeMap<String, Vec<String>>, sealed: BTreeSet<String>, words: &BTreeSet<String>) -> Result<(Vault, Values), String> {
        let (mut held, mut in_job, mut for_job) = (Vec::new(), BTreeSet::new(), Values::new());
        let (mut finder, mut inside, mut outside, mut places) = (Finder::default(), Finder::default(), Finder::default(), Finder::default());
        let mut logins = BTreeSet::new();
        for (name, value) in values {
            let goes_there = stand_ins.get(name).is_some_and(|hosts| hosts.iter().any(|pattern| azci_json::fits(pattern, "api.github.com")));
            if goes_there || TOKENS_OF_GITHUB.iter().any(|front| value.starts_with(front)) {
                logins.insert(name.clone());
            }
            match stand_ins.get(name) {
                Some(hosts) => {
                    // a value that was stored with a line break behind it is used without it
                    let value = Zeroizing::new(value.trim_end_matches(['\r', '\n']).to_string());
                    let text = stand_in(&value)?;
                    finder.add(name, &text);
                    places.add(name, &text);
                    // the job never has the value: when it sends it all the same, a host has told it
                    if !words.contains(name) {
                        finder.add(name, &value);
                        outside.add(name, &value);
                    }
                    for_job.insert(name.clone(), Zeroizing::new(text.clone()));
                    held.push(Held { name: name.clone(), value, stand_in: text, hosts: hosts.clone() });
                }
                None => {
                    if !words.contains(name) {
                        finder.add(name, value);
                        inside.add(name, value);
                    }
                    in_job.insert(name.clone());
                    for_job.insert(name.clone(), value.clone());
                }
            }
        }
        // the longest first: a stand-in that holds another one is replaced whole
        held.sort_by_key(|one| std::cmp::Reverse(one.stand_in.len()));
        let names = Finder::for_names(&[&inside, &outside]);
        Ok((Vault { held, in_job, sealed, finder, names, inside, outside, places, logins }, for_job))
    }

    /// Whether a step that reads these secrets gets no network at all.
    pub fn is_sealed(&self, names: &BTreeSet<String>) -> bool {
        names.iter().any(|name| self.sealed.contains(name))
    }

    /// Whether a step that reads these secrets holds a value itself.
    pub fn holds(&self, names: &BTreeSet<String>) -> bool {
        names.iter().any(|name| self.in_job.contains(name))
    }

    pub fn is_in_job(&self, name: &str) -> bool {
        self.in_job.contains(name)
    }

    /// Whether the secret is a login at GitHub. Any other one is stopped on its way there.
    pub fn is_login_of_github(&self, name: &str) -> bool {
        self.logins.contains(name)
    }

    /// Whether a value is in the job, so that what leaves it is searched.
    pub fn searches(&self) -> bool {
        !self.in_job.is_empty()
    }

    /// Whether the job has secrets at all, the token of its run not counted.
    pub fn is_empty(&self) -> bool {
        self.held.is_empty() && self.in_job.is_empty()
    }

    /// The hosts that a secret of the job may go to.
    pub fn hosts(&self) -> impl Iterator<Item = &str> {
        self.held.iter().flat_map(|one| one.hosts.iter().map(String::as_str))
    }

    /// The values of the secrets that the job does not hold: an answer of a host could carry one back into the log.
    pub fn values(&self) -> impl Iterator<Item = &Zeroizing<String>> {
        self.held.iter().map(|one| &one.value)
    }

    /// A text for a person, without the values.
    pub fn without_values(&self, text: &str) -> String {
        self.held.iter().filter(|one| one.value.len() >= 3).fold(text.to_string(), |text, one| text.replace(one.value.as_str(), "***"))
    }

    /// The first secret in a text, however it is written there.
    pub fn found_in(&self, text: &[u8]) -> Option<&str> {
        self.finder.find(text)
    }

    /// The first secret in the name of a host. Large and small letters are the same there, and a dot can stand between two parts of the secret: a
    /// wildcard opens `ghp-1.abc2def.evil.example` too, and the server of that name reads the whole name.
    pub fn found_in_host(&self, name: &str) -> Option<&str> {
        self.finder.find(name.as_bytes()).or_else(|| self.names.find(&as_a_name(name.as_bytes())))
    }

    /// The first secret of the job in a file or in the files of a folder, with the file. A link is not followed.
    pub fn in_files(&self, path: &std::path::Path) -> Result<Option<(String, std::path::PathBuf)>, String> {
        search_files(&self.inside, path)
    }

    /// The first stand-in in the files of a folder.
    pub fn stand_in_in(&self, path: &std::path::Path) -> Result<Option<(String, std::path::PathBuf)>, String> {
        search_files(&self.places, path)
    }

    /// The first secret of the job in a text.
    pub fn inside(&self, text: &[u8]) -> Option<&str> {
        self.inside.find(text)
    }

    /// Reads a body and hands on only what holds no secret.
    pub fn guard<R: Read>(&self, from: R) -> Guarded<'_, R> {
        Guarded { finder: &self.finder, from, buffer: Vec::new(), at: 0, clean: 0, ended: false, found: None }
    }

    /// Whether a host gets a secret of the job: it knows the value, and could tell it.
    pub fn tells(&self, host: &str) -> bool {
        self.hosts().any(|pattern| azci_json::fits(pattern, host))
    }

    /// The first value that the job is not told, in a header of an answer.
    pub fn told_in(&self, text: &[u8]) -> Option<&str> {
        self.outside.find(text)
    }

    /// Reads the body of an answer and hands on only what holds no value that the job is not told.
    pub fn guard_answer<R: Read>(&self, from: R) -> Guarded<'_, R> {
        Guarded { finder: &self.outside, from, buffer: Vec::new(), at: 0, clean: 0, ended: false, found: None }
    }

    /// The head of a request to `host` with the values in the place of the stand-ins, or why it does not leave.
    pub fn outgoing(&self, host: &str, target: &str, headers: &[(String, String)]) -> Result<Outgoing, Stop> {
        let mut used = BTreeSet::new();
        let stop = |secret: &str, why: String| Err(Stop { secret: secret.to_string(), why });
        let mut out = Vec::with_capacity(headers.len());
        for (name, value) in headers {
            if let Some(found) = self.finder.find(name.as_bytes()) {
                return stop(found, "it is in the name of a header".to_string());
            }
            let basic = value.split_once(' ').filter(|(kind, _)| kind.eq_ignore_ascii_case("basic") && name.eq_ignore_ascii_case("authorization"));
            let opened = basic.and_then(|(_, code)| String::from_utf8(base64_decode(code.trim())?).ok());
            let mut text = opened.clone().unwrap_or_else(|| value.clone());
            // the header without what is replaced in it
            let mut rest = text.clone();
            for one in self.held.iter().filter(|one| !one.stand_in.is_empty()) {
                if !text.contains(&one.stand_in) {
                    continue;
                }
                if !one.hosts.iter().any(|pattern| azci_json::fits(pattern, host)) {
                    return stop(&one.name, format!("it may not go to {host}"));
                }
                if !takes_a_secret(name) {
                    return stop(&one.name, format!("the header {name} is no place for a secret"));
                }
                rest = rest.replace(&one.stand_in, "");
                text = text.replace(&one.stand_in, &one.value);
                used.insert(one.name.clone());
            }
            if opened.is_some() {
                text = format!("Basic {}", base64_encode(text.as_bytes()));
            }
            if text.contains(['\r', '\n', '\0']) {
                return stop(used.iter().next_back().map_or("", String::as_str), "its value has more than one line and fits no header".to_string());
            }
            // what is left in another form was put there to be carried out
            if let Some(found) = self.finder.find(rest.as_bytes()) {
                return stop(found, format!("it is in the header {name}"));
            }
            out.push((name.clone(), text));
        }
        // an address that is a secret (a web hook) is known by the job as its host and a stand-in path
        let mut target = target.to_string();
        for one in &self.held {
            let Some(path) = path_of(&one.stand_in).filter(|path| path.len() > FEWEST_RANDOM && target.starts_with(*path)) else { continue };
            let Some(real) = path_of(&one.value) else { continue };
            let its_own = one.stand_in.split("://").nth(1).is_some_and(|rest| rest.split('/').next().is_some_and(|there| there.rsplit('@').next() == Some(host)));
            if !its_own || !one.hosts.iter().any(|pattern| azci_json::fits(pattern, host)) {
                return stop(&one.name, format!("it may not go to {host}"));
            }
            let behind = target[path.len()..].to_string();
            let readable = crate::door_http::decoded(&behind, true).unwrap_or_default();
            if let Some(found) = self.finder.find(behind.as_bytes()).or_else(|| self.finder.find(readable.as_bytes())) {
                return stop(found, "it is in the address of the request".to_string());
            }
            target = format!("{real}{behind}");
            used.insert(one.name.clone());
            return Ok(Outgoing { target, headers: out, used: used.into_iter().collect() });
        }
        let readable = crate::door_http::decoded(&target, true).unwrap_or_default();
        if let Some(found) = self.finder.find(target.as_bytes()).or_else(|| self.finder.find(readable.as_bytes())) {
            return stop(found, "it is in the address of the request".to_string());
        }
        Ok(Outgoing { target, headers: out, used: used.into_iter().collect() })
    }
}

/// The first text of a finder in a file or in the files of a folder, with the file. A link is not followed.
fn search_files(finder: &Finder, path: &std::path::Path) -> Result<Option<(String, std::path::PathBuf)>, String> {
    if finder.texts.is_empty() {
        return Ok(None);
    }
    search_in(finder, step_read::at(path)?, path, 0)
}

/// [`search_files`] in what stands at `path`, with `deep` folders above it.
fn search_in(finder: &Finder, stands: Stands, path: &std::path::Path, deep: usize) -> Result<Option<(String, std::path::PathBuf)>, String> {
    let failed = |e: io::Error| crate::fsio::io_error(path, &e);
    // a name says as much as a file
    let leads = if let Stands::Link(target) = &stands { target.as_os_str() } else { std::ffi::OsStr::new("") };
    for name in [path.file_name().unwrap_or_default(), leads] {
        if let Some(found) = finder.find(name.to_string_lossy().as_bytes()) {
            return Ok(Some((found.to_string(), path.parent().unwrap_or(path).to_path_buf())));
        }
    }
    match stands {
        Stands::Link(_) | Stands::Other(_) => {}
        Stands::Nothing => return Err(format!("{} is not there", path.display())),
        Stands::Folder(_) if deep >= step_read::MOST_DEEP => return Err(format!("{}: more than {} folders inside each other", path.display(), step_read::MOST_DEEP)),
        Stands::Folder(folder) => {
            for name in folder.names()? {
                if let Some(found) = search_in(finder, folder.at(&name)?, &path.join(&name), deep + 1)? {
                    return Ok(Some(found));
                }
            }
        }
        Stands::File(open) => {
            let mut guarded = Guarded { finder, from: open.bytes(), buffer: Vec::new(), at: 0, clean: 0, ended: false, found: None };
            let read = io::copy(&mut guarded, &mut io::sink());
            if let Some(name) = guarded.found() {
                return Ok(Some((name.to_string(), path.to_path_buf())));
            }
            read.map_err(failed)?;
        }
    }
    Ok(None)
}

/// The path of an address, with what follows it.
fn path_of(address: &str) -> Option<&str> {
    let rest = address.strip_prefix("https://")?;
    rest.find('/').map(|at| &rest[at..])
}

/// Looks for many texts at once.
#[derive(Default)]
struct Finder {
    names: Vec<String>,
    /// The texts by their first two bytes.
    texts: BTreeMap<[u8; 2], Vec<(Zeroizing<Vec<u8>>, usize)>>,
    /// One bit for each pair of bytes that a text begins with.
    starts: Vec<u64>,
}

/// A text as it is compared with the name of a host: small letters, and no dots.
fn as_a_name(text: &[u8]) -> Vec<u8> {
    text.iter().filter(|byte| **byte != b'.').map(u8::to_ascii_lowercase).collect()
}

/// A text without the marks that break it into lines: white space, and `\n` as JSON writes it.
fn pressed(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    let mut at = 0;
    while at < text.len() {
        match text[at] {
            b' ' | b'\t' | b'\r' | b'\n' => at += 1,
            b'\\' if matches!(text.get(at + 1), Some(b'n' | b'r' | b't')) => at += 2,
            byte => {
                out.push(byte);
                at += 1;
            }
        }
    }
    out
}

/// A text of JSON with the letters that stand for its escapes (`\u0026`, `\"`); `None`: there are none in it.
fn unescaped(text: &[u8]) -> Option<Vec<u8>> {
    let mut at = text.iter().position(|byte| *byte == b'\\')?;
    let (mut out, mut changed) = (text[..at].to_vec(), false);
    let unit = |at: usize| {
        let digits = text.get(at..at + 6)?.strip_prefix(b"\\u")?;
        digits.iter().try_fold(0u32, |sum, digit| Some(sum * 16 + char::from(*digit).to_digit(16)?))
    };
    while at < text.len() {
        let (letter, long) = match (text[at], text.get(at + 1)) {
            (b'\\', Some(b'u')) => match (unit(at), unit(at + 6)) {
                (Some(high @ 0xD800..=0xDBFF), Some(low @ 0xDC00..=0xDFFF)) => (char::from_u32(0x10000 + ((high - 0xD800) << 10) + (low - 0xDC00)), 12),
                (Some(one), _) => (char::from_u32(one), 6),
                _ => (None, 1),
            },
            (b'\\', Some(one @ (b'"' | b'\\' | b'/'))) => (Some(char::from(*one)), 2),
            _ => (None, 1),
        };
        match letter {
            Some(letter) => {
                out.extend(letter.encode_utf8(&mut [0; 4]).as_bytes());
                changed = true;
            }
            None => out.extend(&text[at..at + long]),
        }
        at += long;
    }
    changed.then_some(out)
}

/// The ways a value is written that are not the value itself: hex, base64. The log of a step is searched for them.
pub fn other_forms(value: &str) -> Vec<String> {
    let mut finder = Finder::default();
    finder.add("", value);
    let whole = pressed(value.as_bytes());
    let lines: BTreeSet<Vec<u8>> = value.lines().map(|line| pressed(line.as_bytes())).collect();
    finder.texts.into_values().flatten().filter(|(form, _)| **form != whole && !lines.contains(&**form)).filter_map(|(form, _)| String::from_utf8(form.to_vec()).ok()).collect()
}

impl Finder {
    fn add(&mut self, name: &str, value: &str) {
        let at = self.names.len();
        self.names.push(name.to_string());
        self.add_text(at, value);
        // of an address the part that is secret counts by itself: what follows the host, and the password in front of it
        if let Some(path) = path_of(value).filter(|path| path.len() >= FEWEST_RANDOM) {
            self.add_text(at, path);
        }
        let front = value.split_once("://").and_then(|(_, rest)| rest.split(['/', '?', '#']).next()).and_then(|rest| rest.rsplit_once('@'));
        if let Some((_, password)) = front.and_then(|(front, _)| front.split_once(':')) {
            self.add_text(at, password);
        }
    }

    fn add_text(&mut self, at: usize, value: &str) {
        let whole = pressed(value.as_bytes());
        if whole.len() < SHORTEST_SEARCHED {
            return;
        }
        let mut forms: Vec<Vec<u8>> = Vec::new();
        for plain in [value.as_bytes(), value.trim_end().as_bytes()] {
            for hex in [azul_crypto::vectors::encode_hex(plain), azul_crypto::vectors::encode_hex(plain).to_ascii_uppercase()] {
                forms.push(hex.into_bytes());
            }
            // the three ways a value can lie in the groups of base64, without the letters that its neighbours change
            for shift in 0..3usize {
                let code = base64_encode(&[&[0u8; 2][..shift], plain].concat());
                let front = [0, 2, 3][shift];
                let end = (shift + plain.len()) / 3 * 4;
                let Some(inner) = code.get(front..end) else { continue };
                forms.push(inner.as_bytes().to_vec());
                forms.push(inner.replace('+', "-").replace('/', "_").into_bytes());
            }
        }
        let has = |line: &[u8], kind: fn(&u8) -> bool| line.iter().any(kind);
        let odd = |line: &Vec<u8>| line.len() >= SHORTEST_LINE && !line.starts_with(b"-----") && has(line, u8::is_ascii_lowercase) && has(line, u8::is_ascii_uppercase) && has(line, u8::is_ascii_digit);
        forms.extend(value.lines().map(|line| pressed(line.as_bytes())).filter(odd));
        forms.push(whole);
        forms.sort();
        forms.dedup();
        for form in forms {
            self.add_form(at, form);
        }
    }

    fn add_form(&mut self, at: usize, form: Vec<u8>) {
        if form.len() < SHORTEST_SEARCHED {
            return;
        }
        self.starts.resize(1024, 0);
        let start = [form[0], form[1]];
        let bit = usize::from(u16::from_be_bytes(start));
        self.starts[bit / 64] |= 1 << (bit % 64);
        self.texts.entry(start).or_default().push((Zeroizing::new(form), at));
    }

    /// The texts of these for a search in names of hosts ([`as_a_name`]).
    fn for_names(finders: &[&Finder]) -> Finder {
        let mut names = Finder::default();
        for finder in finders {
            let first = names.names.len();
            names.names.extend(finder.names.iter().cloned());
            for (form, at) in finder.texts.values().flatten() {
                names.add_form(first + at, as_a_name(form));
            }
        }
        names
    }

    /// The name of the first secret in the text.
    fn find(&self, text: &[u8]) -> Option<&str> {
        if self.texts.is_empty() || text.len() < SHORTEST_SEARCHED {
            return None;
        }
        self.find_in(text).or_else(|| {
            // JSON, and JSON in a text of JSON
            let once = unescaped(text)?;
            self.find_in(&once).or_else(|| self.find_in(&unescaped(&once)?))
        })
    }

    fn find_in(&self, text: &[u8]) -> Option<&str> {
        let text = pressed(text);
        for at in 0..text.len().saturating_sub(1) {
            let bit = usize::from(u16::from_be_bytes([text[at], text[at + 1]]));
            if self.starts[bit / 64] & (1 << (bit % 64)) == 0 {
                continue;
            }
            let here = &text[at..];
            if let Some((_, name)) = self.texts.get(&[text[at], text[at + 1]]).into_iter().flatten().find(|(form, _)| here.starts_with(form)) {
                return Some(&self.names[*name]);
            }
        }
        None
    }
}

/// A reader that ends with an error when a secret comes along, before a byte of it was handed on.
pub struct Guarded<'a, R> {
    finder: &'a Finder,
    from: R,
    buffer: Vec<u8>,
    /// What was handed on, and what may be.
    at: usize,
    clean: usize,
    ended: bool,
    found: Option<String>,
}

impl<R> Guarded<'_, R> {
    /// The secret that was found.
    pub fn found(&self) -> Option<&str> {
        self.found.as_deref()
    }
}

impl<R: Read> Read for Guarded<'_, R> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        if self.finder.texts.is_empty() {
            return self.from.read(into);
        }
        while self.at == self.clean && !self.ended && self.found.is_none() {
            self.buffer.drain(..self.at);
            self.at = 0;
            let mut more = (&mut self.from).take((WINDOW - self.buffer.len()) as u64);
            more.read_to_end(&mut self.buffer)?;
            self.ended = self.buffer.len() < WINDOW;
            self.found = self.finder.find(&self.buffer).map(str::to_string);
            self.clean = if self.ended { self.buffer.len() } else { WINDOW - HELD_BACK };
        }
        if self.found.is_some() {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "a secret is on its way out"));
        }
        let some = into.len().min(self.clean - self.at);
        into[..some].copy_from_slice(&self.buffer[self.at..self.at + some]);
        self.at += some;
        Ok(some)
    }
}

#[cfg(test)]
#[path = "door_secrets_test.rs"]
mod tests;
