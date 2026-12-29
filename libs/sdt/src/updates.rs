//! What a site that was started from a template is made of, and where newer versions of it are learned. What is known of an app stands in the
//! `update.json` of its template; nothing here names one. Nothing here makes a network call.
//!
//! The core comes from the list of parts of this program ([`crate::parts`]), with its SHA-256. An addition (a plugin, a theme) comes from the directory of
//! its makers: there are too many for a list of ours, and what is known of its file is only that this directory gave it.

use std::{
    cmp::Ordering,
    fs,
    path::{Component, Path, PathBuf},
};

use serde_json::Value;

use crate::{
    error::{Result, SdtError},
    parts, unzip,
};

/// The most that is read of a file to find a version.
const HEAD_BYTES: u64 = 64 << 10;
/// The most additions of one kind that are looked at.
const MOST_ADDONS: usize = 200;
/// The most that an answer of a directory may weigh, and the zip file of an addition.
pub const MOST_ANSWER: u64 = 8 << 20;
pub const MOST_ADDON: u64 = 96 << 20;

static KNOWN: [(&str, &str); 1] = [("wordpress", include_str!("../templates/wordpress/update.json"))];

/// A text in a file behind some words: `$version = '`.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Spot {
    file: String,
    after: String,
}

/// The app itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Core {
    pub name: String,
    /// Which of the parts of the template it is.
    part: usize,
    version: Spot,
    /// The number of the form of its data: when it changes, the older program may not read what the newer one wrote.
    schema: Spot,
    /// The folders that hold nothing but the app: a file that the new version does not have is gone.
    pub replaces: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddonKind {
    Plugin,
    Theme,
}

/// One kind of additions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Addons {
    pub kind: AddonKind,
    /// Its folder in the folder of the site; each addition is a folder in it.
    pub folder: String,
    /// The file of an addition that says its name and version; `*.php` is any one.
    head: String,
    name_after: String,
    version_after: String,
    newest: String,
    files: String,
    /// Files of an addition that have a second place in the site.
    copies: Vec<(String, String)>,
}

/// What is known of the app of a site.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Knowledge {
    /// The name of the template.
    pub template: String,
    pub core: Core,
    pub addons: Vec<Addons>,
    /// The pages that are compared before and after.
    pub pages: Vec<String>,
}

fn bad(why: impl std::fmt::Display) -> SdtError {
    SdtError::io(format!("update.json: {why}"))
}

/// A path below the folder of a site, with no step out of it.
fn inside(text: &str) -> Result<String> {
    let is_plain = !text.is_empty() && !text.contains('\\') && Path::new(text).components().all(|part| matches!(part, Component::Normal(_)));
    if is_plain { Ok(text.to_string()) } else { Err(bad(format!("{text:?} is no path in the folder of the site"))) }
}

fn word<'a>(value: &'a Value, key: &str) -> Result<&'a str> {
    value.get(key).and_then(Value::as_str).ok_or_else(|| bad(format!("no {key}")))
}

fn list<'a>(value: &'a Value, key: &str) -> Result<&'a [Value]> {
    value.get(key).and_then(Value::as_array).map(Vec::as_slice).ok_or_else(|| bad(format!("no {key}")))
}

fn spot(value: &Value, key: &str) -> Result<Spot> {
    let spot = value.get(key).ok_or_else(|| bad(format!("no {key}")))?;
    Ok(Spot { file: inside(word(spot, "file")?)?, after: word(spot, "after")?.to_string() })
}

impl Knowledge {
    fn read(template: &str, text: &str) -> Result<Knowledge> {
        let value: Value = serde_json::from_str(text).map_err(bad)?;
        if value.get("v").and_then(Value::as_u64) != Some(1) {
            return Err(bad("another version"));
        }
        let core = value.get("core").ok_or_else(|| bad("no core"))?;
        let texts = |items: &[Value]| items.iter().map(|item| item.as_str().ok_or_else(|| bad("a list holds something else than a text")).map(str::to_string)).collect::<Result<Vec<_>>>();
        let addons = list(&value, "addons")?.iter().map(|addon| {
            let kind = match word(addon, "kind")? {
                "plugin" => AddonKind::Plugin,
                "theme" => AddonKind::Theme,
                other => return Err(bad(format!("the kind {other:?} is not known"))),
            };
            let copies = list(addon, "copies")?.iter().map(|copy| Ok((inside(word(copy, "from")?)?, inside(word(copy, "to")?)?))).collect::<Result<_>>()?;
            Ok(Addons {
                kind,
                folder: inside(word(addon, "folder")?)?,
                head: word(addon, "head")?.to_string(),
                name_after: word(addon, "name_after")?.to_string(),
                version_after: word(addon, "version_after")?.to_string(),
                newest: word(addon, "newest")?.to_string(),
                files: word(addon, "files")?.to_string(),
                copies,
            })
        });
        Ok(Knowledge {
            template: template.to_string(),
            core: Core {
                name: word(core, "name")?.to_string(),
                part: core.get("part").and_then(Value::as_u64).and_then(|part| usize::try_from(part).ok()).ok_or_else(|| bad("no part"))?,
                version: spot(core, "version")?,
                schema: spot(core, "schema")?,
                replaces: texts(list(core, "replaces")?)?.iter().map(|path| inside(path)).collect::<Result<_>>()?,
            },
            addons: addons.collect::<Result<_>>()?,
            pages: texts(list(&value, "pages")?)?,
        })
    }

    /// The number of the form of the data in files that are not on the disk yet: `file` gives the bytes of a path.
    #[must_use]
    pub fn schema_in<'a>(&self, file: &dyn Fn(&str) -> Option<&'a [u8]>) -> Option<String> {
        version_in(&String::from_utf8_lossy(file(&self.core.schema.file)?), &self.core.schema.after)
    }

    /// The part of the core that this program knows, with its SHA-256.
    #[must_use]
    pub fn newest_core(&self) -> Option<&'static parts::Part> {
        parts::of(&self.template, parts::OWN_LANGUAGE, true)?.get(self.core.part).copied()
    }
}

/// What is known of the site in the folder `dir`: the first template whose app lies there. None for a site of which nothing is known.
///
/// # Errors
///
/// An `update.json` of this program that is not one.
pub fn of_folder(dir: &Path) -> Result<Option<Knowledge>> {
    for (template, text) in KNOWN {
        let knowledge = Knowledge::read(template, text)?;
        if version_at(dir, &knowledge.core.version).is_some() {
            return Ok(Some(knowledge));
        }
    }
    Ok(None)
}

/// The first bytes of a file; none for one that is not there or is no file (a link is followed: the folder is the person's own).
fn head(path: &Path) -> Option<String> {
    use std::io::Read;
    let mut bytes = Vec::new();
    fs::File::open(path).ok()?.take(HEAD_BYTES).read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// A version is digits, letters, dots, `-`, `+` and `_`, and begins with a digit.
#[must_use]
pub fn valid_version(text: &str) -> bool {
    (1..=40).contains(&text.len()) && text.starts_with(|c: char| c.is_ascii_digit()) && text.bytes().all(|b| b.is_ascii_alphanumeric() || b".-+_".contains(&b))
}

/// The version that begins behind `after`.
fn version_in(text: &str, after: &str) -> Option<String> {
    let rest = &text[text.find(after)? + after.len()..];
    let version: String = rest.trim_start_matches([' ', '\t']).chars().take_while(|c| c.is_ascii_alphanumeric() || ".-+_".contains(*c)).collect();
    valid_version(&version).then_some(version)
}

fn version_at(dir: &Path, spot: &Spot) -> Option<String> {
    version_in(&head(&dir.join(&spot.file))?, &spot.after)
}

/// The version of the app in the folder `dir`, and the number of the form of its data.
#[must_use]
pub fn core_in(dir: &Path, core: &Core) -> (Option<String>, Option<String>) {
    (version_at(dir, &core.version), version_at(dir, &core.schema))
}

/// An addition that lies in the folder of the site.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Addon {
    /// The name of its folder, which is its name in the directory of its makers.
    pub slug: String,
    pub name: String,
    pub version: Option<String>,
}

/// Whether `text` can be the name of an addition: it goes into an address and a path.
#[must_use]
pub fn valid_slug(text: &str) -> bool {
    (1..=100).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
}

/// The line behind `after`, without the end of a comment.
fn line_after(text: &str, after: &str) -> Option<String> {
    let rest = text[text.find(after)? + after.len()..].lines().next()?;
    let line: String = rest.trim().trim_end_matches("*/").trim().chars().filter(|c| !c.is_control()).take(80).collect();
    (!line.is_empty()).then_some(line)
}

/// The additions of one kind in the folder `dir`, in the order of their names.
#[must_use]
pub fn addons_in(dir: &Path, kind: &Addons) -> Vec<Addon> {
    let mut slugs: Vec<String> = fs::read_dir(dir.join(&kind.folder))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| valid_slug(name))
        .collect();
    slugs.sort();
    slugs.truncate(MOST_ADDONS);
    slugs.into_iter().filter_map(|slug| read_addon(dir, kind, &slug)).collect()
}

/// One addition; none when no file of it says a name.
#[must_use]
pub fn read_addon(dir: &Path, kind: &Addons, slug: &str) -> Option<Addon> {
    let folder = dir.join(&kind.folder).join(slug);
    let heads: Vec<PathBuf> = match kind.head.strip_prefix('*') {
        None => vec![folder.join(&kind.head)],
        Some(end) => {
            let mut files: Vec<PathBuf> = fs::read_dir(&folder).ok()?.flatten().map(|entry| entry.path()).filter(|path| path.is_file() && path.to_str().is_some_and(|path| path.ends_with(end))).collect();
            files.sort();
            files
        }
    };
    let (name, text) = heads.iter().take(100).find_map(|file| head(file).and_then(|text| line_after(&text, &kind.name_after).map(|name| (name, text))))?;
    Some(Addon { slug: slug.to_string(), name, version: version_in(&text, &kind.version_after) })
}

/// A newer file of an addition, as the directory of its makers names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offered {
    pub version: String,
    pub url: String,
}

impl Addons {
    /// Where the newest version of `slug` is asked for.
    #[must_use]
    pub fn asks_at(&self, slug: &str) -> Option<String> {
        valid_slug(slug).then(|| self.newest.replace("@NAME@", slug))
    }

    /// Reads the answer of the directory. The address of the file must lie where the files of this directory lie.
    ///
    /// # Errors
    ///
    /// The answer names no version, or a file somewhere else.
    pub fn read_answer(&self, slug: &str, answer: &[u8]) -> Result<Offered> {
        let odd = |why: &str| SdtError::io(format!("the directory of the makers of {slug}: {why}"));
        let value: Value = serde_json::from_slice(answer).map_err(|_| odd("its answer is not JSON"))?;
        let text = |key: &str| value.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
        let (version, url) = (text("version"), text("download_link"));
        if !valid_version(&version) {
            return Err(odd("it names no version"));
        }
        let file = url.strip_prefix(&self.files).ok_or_else(|| odd("its file lies somewhere else"))?;
        if file.is_empty() || !file.bytes().all(|b| b.is_ascii_alphanumeric() || b".-_+".contains(&b)) {
            return Err(odd("its file has an odd name"));
        }
        Ok(Offered { version, url })
    }

    /// Unpacks the zip file of `slug` with `put`: the path in the folder of the site, and the bytes. All of it lies in the folder of the addition.
    ///
    /// # Errors
    ///
    /// A damaged file, one that holds something beside the folder of the addition, and what `put` answers.
    pub fn unpack(&self, slug: &str, bytes: &[u8], put: &mut dyn FnMut(&str, &[u8]) -> Result<()>) -> Result<()> {
        unzip::each(bytes, unzip::CAPS, &mut |name, body| {
            let path = Path::new(name);
            if path.components().next() != Some(Component::Normal(slug.as_ref())) || !path.components().all(|part| matches!(part, Component::Normal(_))) {
                return Err(SdtError::unzip(format!("{name} is not in the folder {slug}")));
            }
            for (_, to) in self.copies.iter().filter(|(from, _)| from == name) {
                put(to, &body)?;
            }
            put(&format!("{}/{name}", self.folder), &body)
        })?;
        Ok(())
    }

    /// The second places of the files of `slug`.
    pub fn second_places<'a>(&'a self, slug: &'a str) -> impl Iterator<Item = &'a str> + 'a {
        self.copies.iter().filter(move |(from, _)| from.split('/').next() == Some(slug)).map(|(_, to)| to.as_str())
    }
}

/// Compares two versions number by number: `6.10` is newer than `6.9`, `6.9` newer than `6.9-beta1`. Zeros at the end say nothing: `7.2` is `7.2.0`.
#[must_use]
pub fn order(one: &str, other: &str) -> Ordering {
    // a piece of letters is before the end, and the end is as good as a zero
    #[derive(PartialEq, Eq, PartialOrd, Ord)]
    enum Piece {
        Letters(String),
        Number(u128),
    }
    let pieces = |text: &str| {
        let mut out: Vec<Piece> = Vec::new();
        let mut rest = text;
        while let Some(first) = rest.chars().next() {
            let is_digit = first.is_ascii_digit();
            let end = rest.find(|c: char| c.is_ascii_digit() != is_digit || ".-+_".contains(c)).unwrap_or(rest.len());
            if end == 0 {
                rest = &rest[1..];
                continue;
            }
            out.push(if is_digit { Piece::Number(rest[..end].parse().unwrap_or(u128::MAX)) } else { Piece::Letters(rest[..end].to_ascii_lowercase()) });
            rest = &rest[end..];
        }
        out
    };
    let (one, other) = (pieces(one), pieces(other));
    (0..one.len().max(other.len())).map(|at| one.get(at).unwrap_or(&Piece::Number(0)).cmp(other.get(at).unwrap_or(&Piece::Number(0)))).find(|order| order.is_ne()).unwrap_or(Ordering::Equal)
}

/// The version of the core part, from its address: what lies between the last `-` and `.zip`.
#[must_use]
pub fn version_of_part(part: &parts::Part) -> Option<String> {
    let name = part.url.rsplit('/').next()?.strip_suffix(".zip")?;
    let version = name.rsplit('-').next()?;
    valid_version(version).then(|| version.to_string())
}

#[cfg(test)]
#[path = "updates_test.rs"]
mod tests;
