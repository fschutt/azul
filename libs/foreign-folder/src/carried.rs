//! What of a git repository comes from a drive to this computer: with a sync, and with a copy that the person asks for ([`crate::incoming`]).
//!
//! Everybody who writes to a shared drive can write into a repository that is on it, and git starts the programs that `config` and `hooks/` name. So a sync
//! brings only the data of the repository: the objects, and the names of the branches and tags. It is a list of what comes, not of what stays, because git
//! gets new settings every year. The settings are written new, from the two values that the data needs ([`Layout`]).
//!
//! | On the drive | Here |
//! | --- | --- |
//! | `objects/ab/cd…`, `objects/pack/pack-….pack` | the same |
//! | `refs/heads/main`, `packed-refs`, `shallow`, `HEAD` | the same |
//! | `config` | our own |
//! | `index`, in the folder `.git` of a checkout | the same: which files of the checkout git knows |
//! | `hooks/`, `info/`, `objects/info/alternates`, `modules/`, … | nothing |
//!
//! The objects come first and `HEAD` comes last ([`Step`]). Without a `HEAD` git does not take the folder for a repository, so half of one is a folder with files.

use std::fmt;

use crate::{
    repository::{is_commit, is_ref},
    settings::{self, Settings},
};

/// The most bytes of a `config` that are read. A real one has some kB.
pub const CONFIG_BYTES: usize = 256 * 1024;

/// The first line of our own `config`. Lines that the person adds later come after it, and git keeps it.
const OWN: &str = "# azlin: the settings and hooks of this repository are on the drive";

/// What of a file is known when somebody asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Content<'a> {
    /// It was not read yet: the answer goes by its name alone.
    Unread,
    Whole(&'a [u8]),
    /// The first bytes of a large one, 16 or more.
    Start(&'a [u8]),
}

/// The order in which the files are written.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Step {
    Objects,
    /// The names of the branches and tags, which lead to objects.
    Refs,
    /// `HEAD`, which makes the folder a repository.
    Head,
}

/// What a sync does with a file of a repository that somebody else can have written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Carried {
    /// It is written as it is.
    Brought(Step),
    /// `config`: ours is written in its place ([`Layout::text`]).
    OwnConfig,
    /// It stays where it is.
    Held(Held),
}

/// Why a file stays where it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Held {
    /// Its name is not on the list.
    Name,
    /// Its name is, and its content is not what git writes into such a file.
    Content,
}

/// What a sync does with the file `way` of a repository, for example `refs/heads/main`.
///
/// ```
/// use azlin_foreign_folder::carried::{carried, Carried, Content, Held, Step};
/// assert_eq!(carried("refs/heads/main", Content::Whole(b"ref: refs/heads/next\n")), Carried::Brought(Step::Refs));
/// assert_eq!(carried("hooks/post-update", Content::Unread), Carried::Held(Held::Name));
/// ```
#[must_use]
pub fn carried(way: &str, content: Content<'_>) -> Carried {
    let (step, is_right): (Step, fn(Content<'_>) -> bool) = match way {
        "config" => return Carried::OwnConfig,
        "HEAD" => (Step::Head, is_ref_file),
        "packed-refs" => (Step::Refs, |content| is_lines(content, is_packed_ref)),
        "shallow" => (Step::Refs, |content| is_lines(content, is_commit)),
        _ if is_name_of_a_ref(way) => (Step::Refs, is_ref_file),
        _ => match object(way) {
            Some(Object::Loose) => (Step::Objects, is_compressed),
            Some(Object::Pack) => (Step::Objects, |content| starts(content, &[b"PACK\0\0\0\x02", b"PACK\0\0\0\x03"])),
            Some(Object::Index) => (Step::Objects, |content| starts(content, &[b"\xfftOc\0\0\0\x02"])),
            Some(Object::Reverse) => (Step::Objects, |content| starts(content, &[b"RIDX\0\0\0\x01"])),
            None => return Carried::Held(Held::Name),
        },
    };
    if content == Content::Unread || is_right(content) {
        Carried::Brought(step)
    } else {
        Carried::Held(Held::Content)
    }
}

/// Which repository a folder is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Of {
    /// It has no files beside it.
    Bare,
    /// The folder `.git` beside the files of a checkout.
    Checkout,
}

impl Of {
    /// By the last name of the folder. Other spellings of `.git` never come from a drive (`azul_storage::names`).
    #[must_use]
    pub fn folder(folder: &str) -> Of {
        if folder.rsplit('/').next() == Some(".git") {
            Of::Checkout
        } else {
            Of::Bare
        }
    }
}

/// [`carried`] with the `index` of a checkout. Without it git takes every file of the checkout for deleted.
#[must_use]
pub fn carried_of(of: Of, way: &str, content: Content<'_>) -> Carried {
    if of == Of::Bare || way != "index" {
        return carried(way, content);
    }
    if content == Content::Unread || starts(content, &[b"DIRC\0\0\0\x02", b"DIRC\0\0\0\x03", b"DIRC\0\0\0\x04"]) {
        Carried::Brought(Step::Refs)
    } else {
        Carried::Held(Held::Content)
    }
}

/// Whether the folder `way` of a repository can be made here: one that holds data.
#[must_use]
pub fn is_carried_folder(way: &str) -> bool {
    let is_first = |name: &str| name.len() == 2 && is_hex(name);
    matches!(way, "" | "objects" | "objects/pack" | "refs") || is_name_of_a_ref(way) || way.strip_prefix("objects/").is_some_and(is_first)
}

enum Object {
    Loose,
    Pack,
    /// `.idx`: where each object is in the pack.
    Index,
    /// `.rev`: the same from the other side.
    Reverse,
}

fn object(way: &str) -> Option<Object> {
    let (folder, name) = way.strip_prefix("objects/")?.split_once('/')?;
    if folder == "pack" {
        let (name, kind) = name.strip_prefix("pack-")?.split_once('.')?;
        let kind = match kind {
            "pack" => Object::Pack,
            "idx" => Object::Index,
            "rev" => Object::Reverse,
            _ => return None,
        };
        return is_commit(name).then_some(kind);
    }
    (folder.len() == 2 && is_commit(&format!("{folder}{name}"))).then_some(Object::Loose)
}

fn is_hex(text: &str) -> bool {
    text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Whether `way` is in `refs`, with a name that git gives a branch or a folder of branches.
pub(crate) fn is_name_of_a_ref(way: &str) -> bool {
    is_ref(way) && !way.ends_with('.') && !way.contains("@{")
}

fn starts(content: Content<'_>, with: &[&[u8]]) -> bool {
    match content {
        Content::Unread => false,
        Content::Whole(bytes) | Content::Start(bytes) => with.iter().any(|with| bytes.starts_with(with)),
    }
}

/// Whether the bytes begin as those that zlib writes. git compares the whole object with its name when it reads one.
fn is_compressed(content: Content<'_>) -> bool {
    match content {
        Content::Whole([first, second, ..]) | Content::Start([first, second, ..]) => {
            first & 0x0f == 8 && u16::from_be_bytes([*first, *second]) % 31 == 0
        }
        Content::Unread | Content::Whole(_) | Content::Start(_) => false,
    }
}

/// The text of a file that is read as a whole.
fn text(content: Content<'_>) -> Option<&str> {
    match content {
        Content::Whole(bytes) => std::str::from_utf8(bytes).ok(),
        Content::Unread | Content::Start(_) => None,
    }
}

/// A commit, or the name of another ref: `ref: refs/heads/main`.
fn is_ref_file(content: Content<'_>) -> bool {
    text(content).is_some_and(|text| {
        let line = text.strip_suffix('\n').unwrap_or(text);
        is_commit(line) || line.strip_prefix("ref: ").is_some_and(is_name_of_a_ref)
    })
}

fn is_lines(content: Content<'_>, is_line: fn(&str) -> bool) -> bool {
    text(content).is_some_and(|text| text.lines().all(is_line))
}

/// `<commit> refs/tags/v1`, the commit of a signed tag as `^<commit>`, or the first line of the file.
fn is_packed_ref(line: &str) -> bool {
    line.starts_with("# pack-refs with:")
        || line.strip_prefix('^').is_some_and(is_commit)
        || line.split_once(' ').is_some_and(|(commit, name)| is_commit(commit) && is_name_of_a_ref(name))
}

/// `core.repositoryformatversion`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Version {
    #[default]
    Zero,
    One,
}

/// `extensions.objectformat`: how the objects are named.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Format {
    #[default]
    Sha1,
    Sha256,
}

impl Format {
    /// What `extensions.objectformat` has to say. `None`: git needs no such line for SHA-1.
    pub(crate) fn needed(self) -> Option<&'static str> {
        match self {
            Format::Sha1 => None,
            Format::Sha256 => Some("sha256"),
        }
    }
}

/// What of the settings the data needs. Nothing else is taken over, no address of another repository and no other file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Layout {
    pub version: Version,
    pub format: Format,
}

/// Why a repository cannot come with settings of ours.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoLayout {
    /// The `config` has more than [`CONFIG_BYTES`].
    TooLarge,
    NotText,
    /// Its `config` is none that git reads.
    NoConfig(settings::Fault),
    /// This version of the format is not known.
    Version(String),
    /// The objects have names of this kind.
    Format(String),
    /// Its data is kept in a way that is not known, for example `refstorage` or `partialclone`.
    Extension(String),
}

impl fmt::Display for NoLayout {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NoLayout::TooLarge => write!(f, "its config has more than {CONFIG_BYTES} bytes"),
            NoLayout::NotText => write!(f, "its config is no text"),
            NoLayout::NoConfig(fault) => write!(f, "its config cannot be read: {fault}"),
            NoLayout::Version(version) => write!(f, "its format has the version {version:?}"),
            NoLayout::Format(format) => write!(f, "its objects have names of the kind {format:?}"),
            NoLayout::Extension(name) => write!(f, "it needs the extension {name:?} of git"),
        }
    }
}

/// The settings that stand in a `config`.
pub(crate) fn read(config: &[u8]) -> Result<Settings, NoLayout> {
    if config.len() > CONFIG_BYTES {
        return Err(NoLayout::TooLarge);
    }
    let config = std::str::from_utf8(config).map_err(|_| NoLayout::NotText)?;
    Settings::read(config).map_err(NoLayout::NoConfig)
}

impl Layout {
    /// Reads it out of the `config` of a repository.
    ///
    /// # Errors
    ///
    /// [`NoLayout`]: the data is kept in a way that this version does not know.
    pub fn read(config: &[u8]) -> Result<Layout, NoLayout> {
        Layout::of(&read(config)?)
    }

    pub(crate) fn of(settings: &Settings) -> Result<Layout, NoLayout> {
        if let Some(other) = settings.0.iter().find(|one| one.section == "extensions" && one.name != "objectformat") {
            return Err(NoLayout::Extension(other.name.clone()));
        }
        let version = match settings.last("core", None, "repositoryformatversion") {
            None | Some("0") => Version::Zero,
            Some("1") => Version::One,
            Some(other) => return Err(NoLayout::Version(other.to_string())),
        };
        match settings.last("extensions", None, "objectformat") {
            None | Some("sha1") => Ok(Layout { version, format: Format::Sha1 }),
            // git reads this extension only with the version 1
            Some("sha256") => Ok(Layout { version: Version::One, format: Format::Sha256 }),
            Some(other) => Err(NoLayout::Format(other.to_string())),
        }
    }

    /// The `config` that is written here, for a folder without a checkout.
    #[must_use]
    pub fn text(self) -> String {
        self.text_of(Of::Bare)
    }

    /// The same for each kind of folder. A drive does not keep which files are programs, so git must not take that for a change.
    #[must_use]
    pub fn text_of(self, of: Of) -> String {
        let kind = match of {
            Of::Bare => "bare = true",
            Of::Checkout => "bare = false\n\tfilemode = false",
        };
        let version = match self.version {
            Version::Zero => 0,
            Version::One => 1,
        };
        let format = match self.format {
            Format::Sha1 => "",
            Format::Sha256 => "[extensions]\n\tobjectformat = sha256\n",
        };
        format!("{OWN}\n[core]\n\trepositoryformatversion = {version}\n\t{kind}\n{format}")
    }
}

/// Who wrote the `config` of a repository on this computer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Author {
    /// git or a person: the repository was made here.
    Person,
    /// We did: every byte is as a sync or a copy writes it ([`Layout::text_of`]).
    Sync,
    /// It has our first line and other lines after it. In a folder that git takes for a repository already, the person can have added them. In any other folder
    /// somebody can have put the whole file on the drive, with our first line and a program after it, and it came here as an ordinary file. So it is not ours there.
    FirstLineOnly,
}

/// Tells it by all bytes, and else by the first line, which git keeps when it writes a setting.
#[must_use]
pub fn author(config: &[u8]) -> Author {
    let mut ours = [Version::Zero, Version::One].into_iter().flat_map(|version| {
        let layouts = [Format::Sha1, Format::Sha256].map(|format| Layout { version, format });
        layouts.into_iter().flat_map(|layout| [Of::Bare, Of::Checkout].map(|of| layout.text_of(of)))
    });
    if ours.any(|text| text.as_bytes() == config) {
        return Author::Sync;
    }
    match config.strip_prefix(OWN.as_bytes()) {
        Some([b'\n', ..] | [b'\r', b'\n', ..]) => Author::FirstLineOnly,
        Some(_) | None => Author::Person,
    }
}

#[cfg(test)]
#[path = "carried_test.rs"]
mod tests;
