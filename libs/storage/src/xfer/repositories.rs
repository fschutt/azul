//! A git repository that a copy brings from a drive to this computer.
//!
//! Everybody who writes to a shared drive can write into a repository on it, and git starts the programs that its settings and hooks name. So its data
//! comes, with a `config` of ours, and its settings and hooks stay on the drive. The list is in `azlin_foreign_folder::carried`; the sync has the same one.
//! `HEAD` is written last: without it the folder is one with files, and git reads nothing in it.

use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    fmt,
    path::Path,
};

use azlin_foreign_folder::{
    carried::{is_carried_folder, Carried, Content, Layout, Of, Step, CONFIG_BYTES},
    incoming::{self, inside, way_in, New, Repositories},
};

pub use azlin_foreign_folder::incoming::heads;

use super::plan::{Plan, PlannedFile};
use crate::{beneath::Dir, ops, ByteRange, Drive, DriveError, Precondition};

/// The most bytes of a list of branches that are read. The one of a very large repository has some MB.
const LIST_BYTES: u64 = 64 << 20;

/// What of a repository does not come.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stays {
    /// Its folder at the target: `team/design`.
    pub folder: String,
    pub what: What,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum What {
    SettingsAndHooks,
    /// Nothing of it comes, for this reason.
    Everything(String),
}

/// A repository whose data comes to a folder that is none yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Coming {
    /// Its folder at the target: `team/design`.
    pub folder: String,
    /// What of its settings the data needs.
    pub layout: Layout,
}

impl fmt::Display for What {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            What::SettingsAndHooks => write!(f, "{}", incoming::Stays::Settings),
            What::Everything(why) => write!(f, "this git repository was not copied: {why}"),
        }
    }
}

/// Takes out of the plan what stays on the drive, and puts `HEAD` of each repository after its other files.
pub(super) fn only_data(plan: &mut Plan, source: &dyn Drive, target: &dyn Drive) -> Result<(), DriveError> {
    let planned: BTreeSet<String> =
        plan.files.iter().map(|file| file.target_key.as_str()).chain(plan.folders.iter().map(|folder| folder.trim_end_matches('/'))).map(str::to_string).collect();
    let here = names_around(target, &planned)?;
    let all: BTreeSet<String> = planned.iter().chain(&here).cloned().collect();
    let all = Repositories::with_checkouts(&all);
    let whole_here = Repositories::among(here.iter().map(String::as_str));

    let mut stays: BTreeMap<String, What> = BTreeMap::new();
    let mut configs: BTreeMap<String, PlannedFile> = BTreeMap::new();
    let mut taken_out: HashSet<String> = HashSet::new();
    let mut keep_out = |folder: &str, key: &str, stays: &mut BTreeMap<String, What>| {
        stays.entry(folder.to_string()).or_insert(What::SettingsAndHooks);
        taken_out.insert(key.to_string());
        false
    };
    plan.files.retain(|file| {
        let key = file.target_key.as_str();
        if let Some(folder) = incoming::folder_of_link(key) {
            return keep_out(folder, key, &mut stays);
        }
        let Some((folder, what)) = all.what_of(key, Content::Unread) else { return true };
        match what {
            Carried::Brought(_) => true,
            Carried::OwnConfig => {
                configs.insert(folder.to_string(), file.clone());
                keep_out(folder, key, &mut stays)
            }
            Carried::Held(_) => keep_out(folder, key, &mut stays),
        }
    });
    plan.folders.retain(|key| {
        let name = key.trim_end_matches('/');
        match all.around(name) {
            Some(folder) if !is_carried_folder(way_in(folder, name)) => keep_out(folder, key, &mut stays),
            Some(_) | None => true,
        }
    });

    for folder in all.folders().iter().filter(|folder| !whole_here.folders().contains(*folder)) {
        let is_inside = |key: &str| incoming::is_in(folder, key);
        if !plan.files.iter().any(|file| is_inside(&file.target_key)) {
            continue;
        }
        match layout(folder, plan, configs.get(folder), &here, source) {
            Ok(layout) => {
                plan.folders.extend(["objects/pack/", "refs/heads/"].map(|way| inside(folder, way)));
                plan.repositories.push(Coming { folder: folder.clone(), layout });
            }
            Err(why) => {
                stays.insert(folder.clone(), What::Everything(why));
                taken_out.extend(plan.files.iter().map(|file| file.target_key.clone()).filter(|key| is_inside(key)));
                taken_out.extend(plan.folders.iter().filter(|key| is_inside(key)).cloned());
                plan.files.retain(|file| !is_inside(&file.target_key));
                plan.folders.retain(|key| !is_inside(key));
            }
        }
    }
    plan.files.sort_by_key(|file| match all.what_of(&file.target_key, Content::Unread) {
        Some((_, Carried::Brought(step))) => step,
        Some((_, Carried::OwnConfig | Carried::Held(_))) | None => Step::Objects,
    });
    plan.tops.retain(|top| !taken_out.contains(top));
    plan.stays = stays.into_iter().map(|(folder, what)| Stays { folder, what }).collect();
    Ok(())
}

/// What the `config` of a repository that comes has to say, or why the repository cannot come.
fn layout(folder: &str, plan: &Plan, config: Option<&PlannedFile>, here: &BTreeSet<String>, source: &dyn Drive) -> Result<Layout, String> {
    let head = inside(folder, "HEAD");
    if here.iter().any(|name| name.eq_ignore_ascii_case(&head)) {
        return Err(String::from("a file HEAD lies in the folder already"));
    }
    if !plan.files.iter().any(|file| file.target_key == head) {
        return Err(String::from("it has no file HEAD"));
    }
    let Some(config) = config.filter(|config| config.size != Some(0)) else { return Ok(Layout::default()) };
    // one byte more than the most: such a one is refused
    let start = source.get_range(&config.source_key, ByteRange::new(0, Some(CONFIG_BYTES as u64))).map_err(|why| format!("its config cannot be read ({why})"))?;
    Layout::read(&start).map_err(|why| why.to_string())
}

/// What lies in the folders above `keys` at the target.
fn names_around(target: &dyn Drive, keys: &BTreeSet<String>) -> Result<BTreeSet<String>, DriveError> {
    // with the `/` at the end what is below a folder comes right after it
    let folders: BTreeSet<&str> = keys.iter().flat_map(|key| std::iter::once("").chain(key.match_indices('/').map(move |(at, _)| &key[..=at]))).collect();
    let mut names = BTreeSet::new();
    let mut missing: Option<&str> = None;
    for folder in folders {
        if missing.is_some_and(|gone| folder.starts_with(gone)) {
            continue;
        }
        if !folder.is_empty() && !ops::folder_exists(target, folder)? {
            missing = Some(folder);
            continue;
        }
        let level = match ops::list_folder_all(target, folder) {
            Ok(level) => level,
            // the root of a drive that is not made yet
            Err(DriveError::NotFound { .. }) => continue,
            Err(why) => return Err(why),
        };
        names.extend(level.folders.iter().map(|key| key.trim_end_matches('/').to_string()));
        names.extend(level.objects.into_iter().map(|file| file.key));
    }
    Ok(names)
}

/// Whether a file of a drive can be written to `path` now, by what lies around it. For a program that writes one file after the other, as `azdrive get` does.
///
/// # Errors
///
/// Why it is not written.
pub fn can_come(path: &Path) -> Result<(), incoming::Stays> {
    incoming::can_come_to(path, New::File(Content::Unread))
}

/// The same once more, right before the file gets the name `name` in the open `folder`: a sync can have brought the rest of a repository while the file came.
///
/// # Errors
///
/// Why it is not written.
pub fn can_come_into(folder: &Dir, name: &str) -> Result<(), incoming::Stays> {
    incoming::can_come_into(folder, name, New::File(Content::Unread))
}

/// Whether `file` can be written to this disk now, by what lies around it. A drive that is no folder here has nothing that git reads. This is asked so that
/// nobody waits for a file that stays on the drive. [`crate::transfer`] asks again when the file has come.
pub(super) fn before(file: &PlannedFile, source: &dyn Drive, target: &dyn Drive) -> Result<(), DriveError> {
    match (source.local_path(&file.source_key), target.local_path(&file.target_key)) {
        (None, Some(path)) => can_come(&path).map_err(|why| DriveError::Unsupported(why.to_string())),
        (Some(_), _) | (None, None) => Ok(()),
    }
}

/// Before `HEAD` is written: everything else of the repository is there, and `config` is ours.
pub(super) fn settle(file: &PlannedFile, plan: &Plan, failed: &[(String, DriveError)], target: &dyn Drive) -> Result<(), DriveError> {
    let Some(coming) = plan.repositories.iter().find(|one| inside(&one.folder, "HEAD") == file.target_key) else { return Ok(()) };
    let failed: HashSet<&str> = failed.iter().map(|(key, _)| key.as_str()).collect();
    let missing = plan.files.iter().filter(|other| incoming::is_in(&coming.folder, &other.target_key) && failed.contains(other.source_key.as_str())).count();
    if missing > 0 {
        return Err(DriveError::Unsupported(format!("{missing} files of this git repository were not copied, so git does not see it yet")));
    }
    let config = inside(&coming.folder, "config");
    let text = coming.layout.text_of(Of::folder(&coming.folder));
    match target.put_if(&config, text.as_bytes(), &Precondition::Absent) {
        Ok(_) => Ok(()),
        // Ours from a copy that was stopped has the same bytes. git would obey any other one as soon as `HEAD` is there.
        Err(DriveError::Conflict { .. }) => {
            let lies_here = target.get_range(&config, ByteRange::new(0, Some(text.len() as u64)))?;
            if lies_here == text.as_bytes() {
                Ok(())
            } else {
                Err(DriveError::Unsupported(incoming::Stays::LiesHere(String::from("config")).to_string()))
            }
        }
        Err(why) => Err(why),
    }
}

/// Whether a file that was written is one that git writes under this name. Another one is taken away again, and its repository gets no `HEAD`.
pub(super) fn is_right(file: &PlannedFile, plan: &Plan, target: &dyn Drive) -> Result<(), DriveError> {
    let Some(coming) = plan.repositories.iter().find(|one| incoming::is_in(&one.folder, &file.target_key)) else { return Ok(()) };
    let way = way_in(&coming.folder, &file.target_key);
    let most = if way.starts_with("objects/") || way == "index" { 16 } else { LIST_BYTES };
    let wrong = || match target.delete(&file.target_key) {
        Ok(()) => DriveError::Unsupported(String::from("it is no file of this name as git writes one")),
        Err(why) => why,
    };
    let bytes = match target.get_range(&file.target_key, ByteRange::new(0, Some(most - 1))) {
        Ok(bytes) => bytes,
        Err(DriveError::InvalidRange { .. }) => return Err(wrong()),
        Err(why) => return Err(why),
    };
    let content = if bytes.len() as u64 == most { Content::Start(&bytes) } else { Content::Whole(&bytes) };
    match azlin_foreign_folder::carried::carried_of(Of::folder(&coming.folder), way, content) {
        Carried::Brought(_) => Ok(()),
        Carried::OwnConfig | Carried::Held(_) => Err(wrong()),
    }
}

/// The files of a move that stay on the drive too, because their repository did not come as a whole.
pub(super) fn not_whole<'a>(plan: &'a Plan, copied: &[(String, String)]) -> HashSet<&'a str> {
    let there: HashSet<&str> = copied.iter().map(|(_, to)| to.as_str()).collect();
    let short = plan.repositories.iter().filter(|one| {
        let head = inside(&one.folder, "HEAD");
        plan.files.iter().any(|file| file.target_key == head) && !there.contains(head.as_str())
    });
    short.flat_map(|one| plan.files.iter().filter(move |file| incoming::is_in(&one.folder, &file.target_key))).map(|file| file.source_key.as_str()).collect()
}
