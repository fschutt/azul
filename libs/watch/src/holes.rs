//! Holes in the programs of others: whether an advisory touches the version that is used here. It reads the answers of the lists and knows no network
//! and no clock. The words of an advisory are data, like the lines of a log; what it says about versions is compared here, by rule. A range that
//! cannot be read is never "not touched".

use std::cmp::Ordering;

use serde::{Deserialize, Serialize};

/// The most advisories taken from one answer, and the most text lines of one advisory.
const MOST: usize = 200;
const MOST_LINES: usize = 60;

/// Whether a version is touched.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Touches {
    Yes,
    No,
    /// The range or the version cannot be read.
    #[serde(other)]
    NotKnown,
}

/// An advisory that may touch a program that is used here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hole {
    /// `GHSA-...`, `RUSTSEC-...`, `CVE-...`.
    pub id: String,
    pub touches: Touches,
    /// The first fixed version, as the advisory names it.
    pub fixed: Option<String>,
    /// Text of the advisory, written by others.
    pub words: Vec<String>,
}

/// The numbers of a version, and whether something follows them that is no number (`-rc1`).
fn numbers(version: &str) -> Option<(Vec<u64>, bool)> {
    let text = version.trim().trim_start_matches(['v', 'V', '=']).trim();
    let mut out = Vec::new();
    let mut rest = text;
    loop {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            break;
        }
        out.push(rest[..digits].parse().ok()?);
        rest = &rest[digits..];
        match rest.strip_prefix('.') {
            Some(after) if after.starts_with(|character: char| character.is_ascii_digit()) => rest = after,
            Some(_) | None => break,
        }
    }
    // what stands after a plus is no part of the order
    let has_more = !rest.is_empty() && !rest.starts_with('+');
    (!out.is_empty() && out.len() <= 6).then_some((out, has_more))
}

/// `None` when the order cannot be told.
fn order(one: &str, other: &str) -> Option<Ordering> {
    let ((mut one, one_more), (mut other, other_more)) = (numbers(one)?, numbers(other)?);
    let length = one.len().max(other.len());
    one.resize(length, 0);
    other.resize(length, 0);
    match one.cmp(&other) {
        // 1.4.0-rc1 against 1.4.0
        Ordering::Equal if one_more || other_more => None,
        order => Some(order),
    }
}

/// Whether `version` is in a range as advisories write it: `>= 1.0.0, < 1.3.2`; `1.2.0, 1.2.1` (each of them); `1.2.0 - 1.2.9` (both ends are in it).
pub fn touches(range: &str, version: &str) -> Touches {
    let (mut limits, mut single) = (Vec::new(), Vec::new());
    for part in range.split(',').map(str::trim) {
        let end = part.find(|character: char| !"<>=".contains(character)).unwrap_or(part.len());
        let (sign, limit) = part.split_at(end);
        let is_in = |wanted: fn(Ordering) -> bool, limit: &str| {
            let limit = limit.trim();
            let order = if limit.contains(char::is_whitespace) { None } else { order(version, limit) };
            order.map_or(Touches::NotKnown, |order| if wanted(order) { Touches::Yes } else { Touches::No })
        };
        match sign {
            "<" => limits.push(is_in(Ordering::is_lt, limit)),
            "<=" => limits.push(is_in(Ordering::is_le, limit)),
            ">" => limits.push(is_in(Ordering::is_gt, limit)),
            ">=" => limits.push(is_in(Ordering::is_ge, limit)),
            "" => single.push(match limit.split_once(" - ") {
                Some((from, to)) => all([is_in(Ordering::is_ge, from), is_in(Ordering::is_le, to)].into_iter()),
                None => is_in(Ordering::is_eq, limit),
            }),
            "=" | "==" => single.push(is_in(Ordering::is_eq, limit)),
            _ => return Touches::NotKnown,
        }
    }
    match (limits.is_empty(), single.is_empty()) {
        (false, true) => all(limits.into_iter()),
        (true, false) => any(single.into_iter()),
        // a list and limits in one range, such as `1.2.0, < 1.5`: how they combine is undefined, so the range counts as unreadable
        (false, false) | (true, true) => Touches::NotKnown,
    }
}

/// Every part has to be met; one that is surely not is enough for no.
fn all(parts: impl Iterator<Item = Touches>) -> Touches {
    parts.fold(Touches::Yes, |held, one| match (held, one) {
        (Touches::No, _) | (_, Touches::No) => Touches::No,
        (Touches::NotKnown, _) | (_, Touches::NotKnown) => Touches::NotKnown,
        (Touches::Yes, Touches::Yes) => Touches::Yes,
    })
}

/// Whether the versions that an advisory calls fixed say that `version` has the fix. A project that fixes several lines writes `< 8.3.36` and
/// `< 8.4.23` beside each other: 8.3.38 is below the second one and has the fix all the same. When an advisory names several fixed versions of one line,
/// for example 1.2.3 for one package and 1.2.9 for another, only 1.2.9 has them all; for 1.2.5 the ranges decide.
fn has_the_fix(parts: &[Vulnerable], version: &str) -> bool {
    let line = |text: &str| numbers(text).map(|(numbers, _)| (numbers.first().copied(), numbers.get(1).copied().unwrap_or(0)));
    let is_from = |fixed: &str| order(version, fixed).is_some_and(Ordering::is_ge);
    let named = |part: &Vulnerable| -> Vec<String> { part.patched_versions.iter().flat_map(|text| text.split(',')).map(|one| one.trim().trim_end_matches('.').to_string()).filter(|one| !one.is_empty()).collect() };
    let of_this_line: Vec<String> = parts.iter().flat_map(named).filter(|fixed| line(fixed).is_some() && line(fixed) == line(version)).collect();
    let of_its_line = !of_this_line.is_empty() && of_this_line.iter().all(|fixed| is_from(fixed));
    // a range without an end was written before the fix was there
    let is_open = |part: &Vulnerable| part.vulnerable_version_range.as_deref().is_some_and(|range| range.contains('>') && !range.contains('<'));
    let of_open_ranges = !parts.is_empty() && parts.iter().all(|part| is_open(part) && !named(part).is_empty() && named(part).iter().all(|fixed| is_from(fixed)));
    of_its_line || of_open_ranges
}

/// One of several ranges is enough.
fn any(all: impl Iterator<Item = Touches>) -> Touches {
    let mut out = None;
    for one in all {
        out = match (out, one) {
            (_, Touches::Yes) => return Touches::Yes,
            (_, Touches::NotKnown) | (Some(Touches::NotKnown), _) => Some(Touches::NotKnown),
            (_, Touches::No) => Some(Touches::No),
        };
    }
    // an advisory that names no version may be about every one
    out.unwrap_or(Touches::NotKnown)
}

#[derive(Deserialize)]
struct Advisory {
    ghsa_id: String,
    #[serde(default)]
    summary: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    severity: Option<String>,
    #[serde(default)]
    withdrawn_at: Option<String>,
    #[serde(default)]
    vulnerabilities: Option<Vec<Vulnerable>>,
}

#[derive(Deserialize)]
struct Vulnerable {
    #[serde(default)]
    vulnerable_version_range: Option<String>,
    #[serde(default)]
    patched_versions: Option<String>,
}

/// The advisories of a project as GitHub lists them (`/repos/OWNER/NAME/security-advisories`), without those that do not touch `version`.
///
/// # Errors
///
/// That the answer is no such list: that is not "no holes".
pub fn of_project(answer: &str, version: &str) -> Result<Vec<Hole>, String> {
    let list: Vec<Advisory> = serde_json::from_str(answer).map_err(|error| format!("the list of advisories cannot be read: {error}"))?;
    let holes = list.into_iter().take(MOST).filter(|advisory| advisory.withdrawn_at.is_none()).map(|advisory| {
        let parts = advisory.vulnerabilities.unwrap_or_default();
        let in_range = any(parts.iter().map(|part| part.vulnerable_version_range.as_deref().map_or(Touches::NotKnown, |range| touches(range, version))));
        let touches = if has_the_fix(&parts, version) { Touches::No } else { in_range };
        let fixed: Vec<&str> = parts.iter().filter_map(|part| part.patched_versions.as_deref()).map(str::trim).filter(|text| !text.is_empty()).collect();
        let fixed = (!fixed.is_empty()).then(|| fixed.join(", "));
        let mut words = vec![format!("severity: {}", advisory.severity.unwrap_or_default()), format!("summary: {}", advisory.summary.unwrap_or_default())];
        words.extend(parts.iter().filter_map(|part| part.vulnerable_version_range.as_ref()).map(|range| format!("versions: {range}")));
        words.extend(advisory.description.unwrap_or_default().lines().take(MOST_LINES).map(str::to_string));
        Hole { id: advisory.ghsa_id, touches, fixed, words }
    });
    Ok(holes.filter(|hole| hole.touches != Touches::No).collect())
}

/// A package in a system of packages, as the shared database names them (`crates.io`, `Debian:13`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Package {
    pub ecosystem: String,
    pub name: String,
    pub version: String,
}

/// The question to the shared database (`https://api.osv.dev/v1/querybatch`) for many packages at once.
#[must_use]
pub fn question(packages: &[Package]) -> String {
    let queries: Vec<_> = packages.iter().map(|package| serde_json::json!({ "package": { "name": package.name, "ecosystem": package.ecosystem }, "version": package.version })).collect();
    serde_json::json!({ "queries": queries }).to_string()
}

#[derive(Deserialize)]
struct Batch {
    results: Vec<Found>,
}

#[derive(Default, Deserialize)]
struct Found {
    #[serde(default)]
    vulns: Vec<Named>,
    #[serde(default)]
    next_page_token: Option<String>,
}

#[derive(Deserialize)]
struct Named {
    id: String,
}

/// What the shared database found, one entry for each package of the question. It compared the versions itself.
///
/// # Errors
///
/// That the answer does not fit the question, or that it is not whole.
pub fn of_database(answer: &str, asked: usize) -> Result<Vec<Vec<String>>, String> {
    let batch: Batch = serde_json::from_str(answer).map_err(|error| format!("the answer of the database cannot be read: {error}"))?;
    if batch.results.len() != asked {
        return Err(format!("the database answered for {} of {asked} packages", batch.results.len()));
    }
    if batch.results.iter().any(|found| found.next_page_token.is_some()) {
        return Err("the answer of the database goes on on another page".to_string());
    }
    Ok(batch.results.into_iter().map(|found| found.vulns.into_iter().take(MOST).map(|named| named.id).collect()).collect())
}

/// The holes of a program of ours that its signed manifest names, without those that do not touch `version`:
/// `hole ID WEIGHT FROM BELOW WORDS...`, as in the list of the mail server. `FROM` is the first version with the hole (`-`: all before), `BELOW` the
/// first one without it. The caller has checked the signature.
#[must_use]
pub fn of_manifest(manifest: &str, version: &str) -> Vec<Hole> {
    let holes = manifest.lines().filter_map(|line| line.strip_prefix("hole ")).take(MOST).map(|line| {
        let mut parts = line.splitn(5, ' ');
        let [id, weight, from, below] = std::array::from_fn(|_| parts.next().unwrap_or_default());
        let range = if from == "-" { format!("< {below}") } else { format!(">= {from}, < {below}") };
        let words = vec![format!("severity: {weight}"), format!("summary: {}", parts.next().unwrap_or_default())];
        Hole { id: id.to_string(), touches: touches(&range, version), fixed: (!below.is_empty()).then(|| below.to_string()), words }
    });
    holes.filter(|hole| hole.touches != Touches::No).collect()
}

#[derive(Deserialize)]
struct NodeRelease {
    version: String,
    #[serde(default)]
    security: bool,
    #[serde(default)]
    date: String,
}

/// The releases of Node (`https://nodejs.org/dist/index.json`): the ones of the same line that are later than `version` and fix a hole. The project
/// keeps no list of advisories that a program can read.
///
/// # Errors
///
/// That the answer is no such list, or that `version` has no number.
pub fn of_node(answer: &str, version: &str) -> Result<Vec<Hole>, String> {
    let list: Vec<NodeRelease> = serde_json::from_str(answer).map_err(|error| format!("the list of the releases cannot be read: {error}"))?;
    let line = |text: &str| numbers(text).and_then(|(numbers, _)| numbers.first().copied());
    let own = line(version).ok_or_else(|| format!("{version} is no version"))?;
    let later = list.into_iter().filter(|release| release.security && line(&release.version) == Some(own) && order(&release.version, version) == Some(Ordering::Greater));
    // the first one after ours is enough: whoever goes to the newest has them all
    let first = later.reduce(|held, release| if order(&release.version, &held.version) == Some(Ordering::Less) { release } else { held });
    Ok(first.into_iter().map(|release| Hole { id: format!("node-{}", release.version), touches: Touches::Yes, fixed: Some(release.version), words: vec![format!("security release of {}", release.date)] }).collect())
}

#[derive(Deserialize)]
struct Entry {
    id: String,
    #[serde(default)]
    aliases: Vec<String>,
    #[serde(default)]
    summary: Option<String>,
    #[serde(default)]
    details: Option<String>,
    #[serde(default)]
    withdrawn: Option<String>,
    #[serde(default)]
    affected: Vec<Affected>,
}

#[derive(Deserialize)]
struct Affected {
    #[serde(default)]
    ranges: Vec<Range>,
}

#[derive(Deserialize)]
struct Range {
    #[serde(default)]
    events: Vec<Event>,
}

#[derive(Deserialize)]
struct Event {
    #[serde(default)]
    fixed: Option<String>,
}

/// One entry of the shared database (`https://api.osv.dev/v1/vulns/ID`) and its other names; `None` when it was withdrawn.
///
/// # Errors
///
/// The answer is not an advisory.
pub fn of_entry(answer: &str) -> Result<Option<(Hole, Vec<String>)>, String> {
    let entry: Entry = serde_json::from_str(answer).map_err(|error| format!("the entry of the database cannot be read: {error}"))?;
    if entry.withdrawn.is_some() {
        return Ok(None);
    }
    let fixed: Vec<String> = entry.affected.into_iter().flat_map(|one| one.ranges).flat_map(|range| range.events).filter_map(|event| event.fixed).take(8).collect();
    let mut words = vec![format!("summary: {}", entry.summary.unwrap_or_default())];
    words.extend(entry.details.unwrap_or_default().lines().take(MOST_LINES).map(str::to_string));
    let hole = Hole { id: entry.id, touches: Touches::Yes, fixed: (!fixed.is_empty()).then(|| fixed.join(", ")), words };
    Ok(Some((hole, entry.aliases)))
}

#[cfg(test)]
#[path = "holes_test.rs"]
mod tests;
