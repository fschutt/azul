//! The git repositories in a backup that becomes a folder again.
//!
//! Everybody who holds the public key of a server can make a backup for it, and git starts the programs that `config` and `hooks/` of a repository name. It also
//! starts the ones that a rebase or a cherry-pick under way names, when the person goes on with it: each `exec` line, of which `git status` shows only the next
//! two, and the program of its merge strategy, which it shows nowhere. A sync leaves all these on the drive ([`crate::carried`]). A restored folder has to be complete, so there they lie beside the repository, under a name that git does
//! not read, until the person has looked at them:
//!
//! | In the backup | Restored |
//! | --- | --- |
//! | `shop.git/hooks/pre-receive` | `shop.git/hooks.restored/pre-receive` |
//! | `shop.git/config` | `shop.git/config.restored`, and a `config` of ours with what the data needs ([`settings`]) |
//! | `shop/.git/rebase-merge/`, `rebase-apply/`, `sequencer/` | `shop/.git/rebase-merge.restored/` and so on: git knows of no rebase until it has its old name |
//! | everything else | the same |

use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
};

use crate::{
    carried::{read, Layout, NoLayout, Version},
    incoming::could_be,
    settings::Settings,
};

/// What of a repository can name a program that git starts by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Config,
    /// The settings of one checkout of several.
    ConfigOfCheckout,
    Hooks,
    /// A rebase under way.
    Rebase,
    /// A rebase under way that applies patches, or `git am`.
    RebaseOfPatches,
    /// A cherry-pick or a revert of several commits under way.
    Sequence,
}

impl Part {
    const ALL: [Part; 6] = [Part::Config, Part::ConfigOfCheckout, Part::Hooks, Part::Rebase, Part::RebaseOfPatches, Part::Sequence];

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Part::Config => "config",
            Part::ConfigOfCheckout => "config.worktree",
            Part::Hooks => "hooks",
            Part::Rebase => "rebase-merge",
            Part::RebaseOfPatches => "rebase-apply",
            Part::Sequence => "sequencer",
        }
    }
}

/// One file or folder of a backup that gets another name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Aside<'w> {
    /// Its number among the names.
    pub at: usize,
    /// The folder that git takes for a repository.
    pub folder: &'w [u8],
    pub part: Part,
    /// Its new name in this folder, for example `hooks.restored`.
    pub name: String,
}

/// What git looks for in a folder.
#[derive(Clone, Copy, Debug, Default)]
struct Has {
    head: bool,
    objects: bool,
    refs: bool,
    /// The file that names another folder with the objects, the settings and the hooks.
    common: bool,
}

/// The folder that `way` is in, and its name there. The folder of all of them is empty.
fn split(way: &[u8]) -> (&[u8], &[u8]) {
    match way.iter().rposition(|b| *b == b'/') {
        Some(at) => (&way[..at], &way[at + 1..]),
        None => (&[], way),
    }
}

/// A name that is no text has a sign in the place of each byte that is none. That sign counts for nothing in [`could_be`].
fn text(name: &[u8]) -> Cow<'_, str> {
    String::from_utf8_lossy(name)
}

/// What of `ways` gets another name. `ways` is every file, link and folder of the backup, with `/` between the names, and every folder is among them itself.
///
/// `objects` and `refs` are enough for a repository here. git needs a `HEAD` too, but it can lie in another folder, with a file `commondir` that leads here.
///
/// ```
/// use azlin_foreign_folder::restored::aside;
/// let ways: [&[u8]; 6] = [b"a.git", b"a.git/HEAD", b"a.git/objects", b"a.git/refs", b"a.git/hooks", b"notes/hooks"];
/// let found = aside(ways.iter().copied());
/// assert_eq!(found.iter().map(|one| (one.at, one.name.as_str())).collect::<Vec<_>>(), [(4, "hooks.restored")]);
/// ```
#[must_use]
pub fn aside<'w>(ways: impl Iterator<Item = &'w [u8]> + Clone) -> Vec<Aside<'w>> {
    let mut has: HashMap<&[u8], Has> = HashMap::new();
    for (folder, name) in ways.clone().map(split) {
        let name = text(name);
        let is = |part: &str| could_be(&name, part);
        let one = Has { head: is("HEAD"), objects: is("objects"), refs: is("refs"), common: is("commondir") };
        if one.head || one.objects || one.refs || one.common {
            let all = has.entry(folder).or_default();
            *all = Has { head: all.head || one.head, objects: all.objects || one.objects, refs: all.refs || one.refs, common: all.common || one.common };
        }
    }
    let is_repository = |folder: &[u8]| {
        // `git init` keeps the settings that it finds in a folder `.git`
        could_be(&text(split(folder).1), ".git") || has.get(folder).is_some_and(|has| (has.objects && has.refs) || (has.head && has.common))
    };
    let mut found: Vec<(usize, &[u8], Part)> = Vec::new();
    for (at, (folder, name)) in ways.clone().map(split).enumerate() {
        let name = text(name);
        if let Some(part) = Part::ALL.into_iter().find(|part| could_be(&name, part.name())).filter(|_| is_repository(folder)) {
            found.push((at, folder, part));
        }
    }
    // The names beside them. A folder that was restored and backed up again has a `hooks.restored` already.
    let folders: HashSet<&[u8]> = found.iter().map(|(_, folder, _)| *folder).collect();
    let mut taken: HashMap<&[u8], Vec<Cow<'w, str>>> = HashMap::new();
    for (folder, name) in ways.map(split).filter(|(folder, _)| folders.contains(folder)) {
        taken.entry(folder).or_default().push(text(name));
    }
    let named = |(at, folder, part): (usize, &'w [u8], Part)| {
        let taken = taken.entry(folder).or_default();
        let mut name = format!("{}.restored", part.name());
        let mut number = 2;
        while taken.iter().any(|one| could_be(one, &name)) {
            name = format!("{}.restored-{number}", part.name());
            number += 1;
        }
        taken.push(Cow::Owned(name.clone()));
        Aside { at, folder, part, name }
    };
    found.into_iter().map(named).collect()
}

/// The `config` for a repository whose own one lies beside it: how its data is kept, and whether files lie beside it. Its addresses, its filters and everything
/// else are in its own one.
///
/// # Errors
///
/// [`NoLayout`]: nobody here knows how its data is kept. It gets [`CLOSED`].
pub fn settings(config: &[u8]) -> Result<String, NoLayout> {
    let mut theirs = read(config)?;
    let mut extensions = Vec::new();
    for one in theirs.0.iter().filter(|one| one.section == "extensions") {
        let refused = || NoLayout::Extension(one.name.clone());
        let value = match one.name.as_str() {
            "refstorage" => match one.value.as_deref() {
                Some(value @ ("files" | "reftable")) => value,
                Some(_) | None => return Err(refused()),
            },
            "preciousobjects" | "relativeworktrees" => if one.is_on().ok_or_else(refused)? { "true" } else { "false" },
            // `worktreeconfig` only names one more file with settings, and that one gets another name too. `Layout` knows the kind of the names of the
            // objects, and refuses everything else.
            _ => continue,
        };
        extensions.push((one.name.clone(), value.to_string()));
    }
    theirs.0.retain(|one| one.section != "extensions" || (one.name != "worktreeconfig" && !extensions.iter().any(|(name, _)| *name == one.name)));
    let layout = Layout::of(&theirs)?;

    let mut ours = Settings::default();
    ours.put("core", None, "repositoryformatversion", if layout.version == Version::One { "1" } else { "0" });
    // which kind of folder it is, and what the disk of the backup could keep
    for name in ["bare", "filemode", "symlinks"] {
        if let Some(is_on) = theirs.is_on("core", None, name) {
            ours.put("core", None, name, if is_on { "true" } else { "false" });
        }
    }
    if let Some(format) = layout.format.needed() {
        ours.put("extensions", None, "objectformat", format);
    }
    for (name, value) in extensions {
        ours.put("extensions", None, &name, &value);
    }
    Ok(format!("{FIRST}\n{}", ours.written()))
}

const FIRST: &str = "# azlin: the settings that came with the backup are beside this file, in config.restored";

/// The `config` of a repository when nobody here knows how its data is kept. git opens none that needs an extension it does not know, and names the extension.
/// Without any `config` it would take the data for the usual kind, and `git gc` could remove what the settings protect.
pub static CLOSED: &str = "# azlin: the settings that came with the backup are beside this file, in config.restored. git opens the repository with them
[core]
\trepositoryformatversion = 1
[extensions]
\tsettings-are-in-config-restored = true
";

#[cfg(test)]
#[path = "restored_test.rs"]
mod tests;
