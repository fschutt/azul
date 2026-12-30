//! Two folders of the drive that this disk takes for one.
//!
//! A drive can have the folders `Strasse` and `Straße`. A Mac opens one folder for both names, and a Windows computer does so for `Design` and `design`. If
//! the files of both came into that folder, the next pass would find them all under one of the names. It would take the files of the other name for deleted,
//! and delete them on the drive for everybody.
//!
//! So the folder that is here stays the one that it is, and the other one stays on the drive: no file of it is written here, and nothing of it is changed or
//! deleted on the drive. The disk says which names are one ([`Ways`]). This is asked before the plan is made, because a plan can delete ([`hold`]).
//!
//! Two names are one folder, though, when somebody renames `Photos` to `photos` on the drive. A pass knows a renamed folder by its number on the drive, but the
//! number does not always go with it: another program renames on the storage, or a person in the list of an encrypted drive. Then the drive has nothing under
//! the name that this computer knows, and something under a name with the same letters. So the folder here gets its new name ([`follow`]). Without this, its files
//! would be deleted here, because they are gone on the drive under the old name, and on a Mac they would not come back.

use std::collections::{BTreeMap, BTreeSet};

use azul_storage::beneath::{OtherName, Reached, Root, Ways};

use super::{
    folders,
    local::{BaseEntry, BaseFolder, LocalIndex},
    move_folder_here, moved_scan,
    names::{self, NoPlace},
    problem_of,
    problems::{Code, Problem},
    RemoteIndex, Scan, SyncReport,
};

/// What a pass knows of both sides before its plan.
#[derive(Clone, Copy)]
pub(super) struct Sides<'a> {
    pub(super) scan: &'a Scan,
    pub(super) base: &'a BTreeMap<String, BaseEntry>,
    pub(super) base_folders: &'a BTreeMap<String, BaseFolder>,
    pub(super) remote: &'a RemoteIndex,
    /// A backup sends everything that is here to the drive, whatever the drive says of it.
    pub(super) is_backup: bool,
}

/// A folder of this disk that has several names.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct OneFolder {
    /// Its name on this disk. `None`: the disk does not tell it.
    here: Option<String>,
    /// Its names in the state of the last pass.
    base: BTreeSet<String>,
    /// Its names on the drive.
    remote: BTreeSet<String>,
}

impl OneFolder {
    /// The one name that the drive has for it, when it is not the person who renamed the folder: then the last pass knew it by the name on the drive only, and
    /// its new name goes up.
    fn name_of_drive(&self) -> Option<&String> {
        let mut names = self.remote.iter();
        let name = names.next().filter(|_| names.next().is_none())?;
        let is_renamed_there = self.base.iter().any(|was| was != name);
        is_renamed_there.then_some(name)
    }

    /// The names that stay on the drive, because the folder that is here is another one.
    fn others(self) -> Vec<OtherName> {
        // the person gave the folder another name since the last pass: `Docs` is `docs` now
        let forms = |names: &BTreeSet<String>| names.iter().map(|name| names::nfc(name)).collect::<BTreeSet<_>>();
        let is_renamed_here = self.here.is_some() && self.remote.len() == 1 && forms(&self.base) == forms(&self.remote);
        if is_renamed_here {
            return Vec::new();
        }
        let OneFolder { here, remote, .. } = self;
        remote.into_iter().filter(|name| Some(name) != here.as_ref()).map(|asked| OtherName { asked, here: here.clone() }).collect()
    }
}

/// The folders for which this disk has several names, in the order of their names. A folder in one of them is not looked at.
fn with_several_names(ways: &Ways<'_>, policy: &names::Policy, sides: Sides<'_>) -> Vec<OneFolder> {
    let Sides { scan, base, base_folders, remote, .. } = sides;
    let here: BTreeSet<String> = scan.dirs.iter().map(|key| names::nfc(key)).collect();
    let damaged = remote.damaged.iter().filter(|(_, entry)| !entry.tombstone).map(|(key, _)| key);
    let on_drive = by_name(remote.files.keys().chain(damaged), remote.folders.keys());
    let in_base = by_name(base.keys(), base_folders.keys());
    // the drive's spelling of a name that both have
    let mut all = in_base.clone();
    all.extend(on_drive.iter().map(|(name, folder)| (name.clone(), *folder)));

    // Nothing below one of these is looked at: it is not here, or it goes with the folder that it is in.
    let mut ends: BTreeSet<&str> = BTreeSet::new();
    let mut found: Vec<OtherName> = Vec::new();
    for (name, folder) in &all {
        if here.contains(name) {
            continue;
        }
        if name.rsplit_once('/').is_some_and(|(above, _)| ends.contains(above)) {
            ends.insert(name);
            continue;
        }
        // A name that the rules refuse is made nowhere, and a folder that cannot be opened gets no file: both have their own line in the report.
        let Ok(admitted) = names::admit_synced(policy, folder) else {
            ends.insert(name);
            continue;
        };
        match ways.to_folder(&admitted) {
            // a folder that the rules of this computer leave out has no entry in the scan
            Ok(Reached::There(there)) if there.missing().is_empty() => {}
            Ok(Reached::There(_)) | Err(_) => {
                ends.insert(name);
            }
            Ok(Reached::Other(other)) => {
                ends.insert(name);
                found.push(other);
            }
        }
    }

    // one for each place, and one for each name when the disk does not tell the place
    let mut folders: BTreeMap<(Option<String>, String), OneFolder> = BTreeMap::new();
    for OtherName { asked, here } in found {
        let place = (here.clone(), if here.is_some() { String::new() } else { asked.clone() });
        let folder = folders.entry(place).or_insert_with(|| OneFolder { here: here.clone(), ..OneFolder::default() });
        for name in here.into_iter().chain([asked]) {
            let form = names::nfc(&name);
            folder.base.extend(in_base.get(&form).map(ToString::to_string));
            folder.remote.extend(on_drive.get(&form).map(ToString::to_string));
        }
    }
    folders.into_values().collect()
}

/// The folders by their name in one Unicode form. So each one comes after the folder that it is in.
fn by_name<'k>(files: impl Iterator<Item = &'k String>, folders: impl Iterator<Item = &'k String>) -> BTreeMap<String, &'k str> {
    all_folders(files, folders).into_iter().map(|folder| (names::nfc(folder), folder)).collect()
}

/// The folders with these files, and these folders.
fn all_folders<'k>(files: impl Iterator<Item = &'k String>, folders: impl Iterator<Item = &'k String>) -> BTreeSet<&'k str> {
    let of_files = files.flat_map(|key| key.match_indices('/').map(move |(at, _)| &key[..at]));
    of_files.chain(folders.map(String::as_str)).collect()
}

/// The folders that have a new name on the drive with the same letters ([`names::letters`]). The disk is not asked: on one that keeps `Photos` and `photos` apart,
/// such a folder has a new name too, and its files need not go one by one.
fn in_other_letters(sides: Sides<'_>) -> Vec<OneFolder> {
    let Sides { scan, base, base_folders, remote, .. } = sides;
    let damaged = remote.damaged.iter().filter(|(_, entry)| !entry.tombstone).map(|(key, _)| key);
    let on_drive = all_folders(remote.files.keys().chain(damaged), remote.folders.keys());
    let in_base = all_folders(base.keys(), base_folders.keys());
    // A folder that has the same place, and the letters of its name.
    let same = |folder: &str| {
        let (above, name) = folder.rsplit_once('/').unwrap_or(("", folder));
        (above.to_string(), names::letters(name))
    };
    let mut renamed: BTreeMap<(String, String), OneFolder> = BTreeMap::new();
    for gone in in_base.difference(&on_drive) {
        renamed.entry(same(gone)).or_default().base.insert(gone.to_string());
    }
    if renamed.is_empty() {
        return Vec::new();
    }
    for there in &on_drive {
        if let Some(folder) = renamed.get_mut(&same(there)) {
            folder.remote.insert(there.to_string());
        }
    }
    // The last pass can know the new name too: a program renames one file after the other, and a pass ran in the middle. Then these can be two folders, and only
    // the disk knows it ([`with_several_names`]). The two forms of `é` are one name for every disk that a pass writes to.
    let is_new = |name: &String, was: &BTreeSet<String>| !in_base.contains(name.as_str()) || was.iter().any(|was| names::nfc(was) == names::nfc(name));
    renamed.retain(|_, OneFolder { base, remote, .. }| remote.len() == 1 && remote.iter().all(|name| is_new(name, base)));
    if renamed.is_empty() {
        return Vec::new();
    }
    // A disk that keeps the two names apart can have a folder for each. Then the files of the old one go one by one.
    let mut here: BTreeMap<(String, String), Vec<&String>> = BTreeMap::new();
    for folder in &scan.dirs {
        here.entry(same(folder)).or_default().push(folder);
    }
    renamed
        .into_iter()
        .filter_map(|(place, folder)| match here.get(&place).map(Vec::as_slice) {
            Some([here]) => Some(OneFolder { here: Some((*here).clone()), ..folder }),
            _ => None,
        })
        .collect()
}

/// The folders of the drive for whose name this disk has another folder already, in the order of their names.
pub(super) fn find(ways: &Ways<'_>, policy: &names::Policy, sides: Sides<'_>) -> Vec<OtherName> {
    let mut found: Vec<OtherName> = with_several_names(ways, policy, sides).into_iter().flat_map(OneFolder::others).collect();
    found.sort_by(|a, b| a.asked.cmp(&b.asked));
    found
}

/// What [`follow`] can do with the disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Disk {
    Changes,
    /// A dry run: only what the pass knows gets the new names.
    Stays,
}

/// What became of the folders that the drive renamed only in their letters.
#[derive(Debug, Default)]
pub(super) struct Followed {
    /// The names that the last pass knew, each with the one that it has now.
    pub(super) names: Vec<(String, String)>,
    /// What moved here, for the report.
    pub(super) moved: Vec<(String, String)>,
    pub(super) waiting: Vec<Waiting>,
}

/// A folder that the drive renamed, and that has its old name here still.
#[derive(Debug)]
pub(super) struct Waiting {
    names: BTreeSet<String>,
    problem: Problem,
}

/// Gives the folders of this disk the names that the drive has for them, when it renamed them only in their letters. What the pass knows of them moves too:
/// the state of the last pass with the files that are in the cloud only, and the scan.
///
/// When a pass ends before it saves its state, the folder has its new name and the state has the old one. The next pass finds that here too.
pub(super) fn follow(tree: &Root, policy: &names::Policy, disk: Disk, index: &mut LocalIndex, scan: &mut Scan, remote: &RemoteIndex) -> Followed {
    let mut done = Followed::default();
    // a folder in one of them can have a new name too, and is found when the first one has its own
    loop {
        let sides = Sides { scan: &*scan, base: &index.files, base_folders: &index.folders, remote, is_backup: false };
        // A folder that the scan does not have is left out by the rules of this computer. It stays as it is.
        let is_new = |folder: &OneFolder| {
            let waits = |name: &String| done.waiting.iter().any(|one| one.names.contains(name));
            let is_known = folder.here.as_ref().is_some_and(|here| scan.dirs.contains(here));
            is_known && folder.name_of_drive().is_some_and(|name| !waits(name))
        };
        let mut renamed = in_other_letters(sides);
        renamed.retain(is_new);
        if renamed.is_empty() {
            // a disk can take more names for one than those with the same letters
            renamed = with_several_names(&names::ways(tree), policy, sides);
            renamed.retain(is_new);
        }
        if renamed.is_empty() {
            return done;
        }
        for folder in renamed {
            let (Some(name), Some(here)) = (folder.name_of_drive().cloned(), folder.here.clone()) else { continue };
            if here != name {
                if let Err(why) = rename(tree, policy, disk, &here, &name) {
                    let problem = not_renamed(&here, &name, &why);
                    done.waiting.push(Waiting { names: folder.base.into_iter().chain([here, name]).collect(), problem });
                    continue;
                }
                let moved = [(here, name.clone())];
                moved_scan(scan, &|key| folders::moved(key, &moved));
                done.moved.extend(moved);
            }
            let was: Vec<String> = folder.base.into_iter().filter(|was| *was != name).collect();
            rename_in_state(index, scan, remote, &was, &name);
            done.names.extend(was.into_iter().map(|was| (was, name.clone())));
        }
    }
}

fn rename(tree: &Root, policy: &names::Policy, disk: Disk, here: &str, name: &str) -> Result<(), NoPlace> {
    match disk {
        Disk::Stays => Ok(()),
        // some servers say yes and keep the old letters
        Disk::Changes => move_folder_here(tree, policy, here, name).and_then(|()| names::stands(&names::ways(tree), policy, name)),
    }
}

/// The state of the last pass, with the folders `was` under the one name `now`.
fn rename_in_state(index: &mut LocalIndex, scan: &Scan, remote: &RemoteIndex, was: &[String], now: &str) {
    let moved: Vec<(String, String)> = was.iter().map(|was| (was.clone(), now.to_string())).collect();
    let new = |key: &str| folders::moved(key, &moved);
    let (files, mut stay): (BTreeMap<_, _>, BTreeMap<_, _>) = std::mem::take(&mut index.files).into_iter().partition(|(key, _)| new(key) != *key);
    let mut places: BTreeMap<String, Vec<BaseEntry>> = BTreeMap::new();
    for (key, entry) in files {
        let key = new(&key);
        let of_now = stay.remove(&key);
        let entries = places.entry(key).or_default();
        entries.extend(of_now.into_iter().chain([entry]));
    }
    stay.extend(places.into_iter().filter_map(|(key, entries)| entry_of(scan, &key, entries).map(|entry| (key, entry))));
    index.files = stay;
    let (folders, stay): (BTreeMap<_, _>, BTreeMap<_, _>) = std::mem::take(&mut index.folders).into_iter().partition(|(key, _)| new(key) != *key);
    index.folders = stay;
    for (key, folder) in folders {
        let key = new(&key);
        let id = remote.folders.get(&key).map_or_else(|| folder.id.clone(), |there| there.id.clone());
        index.folders.entry(key).or_insert(BaseFolder { id, ..folder });
    }
    index.kept = std::mem::take(&mut index.kept).into_iter().map(|key| new(&key)).collect();
}

/// The entry that says from which version the file at `key` comes. There is more than one when the drive had several folders with these letters, each with a file
/// of this name. That of the folder which the drive has now is the first. `None`: nobody knows it. Then the file here and the one on the drive both stay, one as a
/// conflict copy when they are not the same.
fn entry_of(scan: &Scan, key: &str, mut entries: Vec<BaseEntry>) -> Option<BaseEntry> {
    if entries.len() < 2 {
        return entries.pop();
    }
    // An app has the file locked, or the person saved it moments ago: this pass has not read it, and the next one finds only what stays here.
    if scan.hides(key) {
        return None;
    }
    match scan.files.get(key) {
        Some(file) => entries.into_iter().filter(|entry| entry.hash == file.hash).max_by_key(|entry| !entry.cloud_only),
        // The person deleted one of them here, and the file on the drive can be the other one.
        None if entries.iter().filter(|entry| !entry.cloud_only).count() > 1 => None,
        None => entries.into_iter().next(),
    }
}

/// What the drive says of deleted files and folders in the folders `names`, also under the new names of those. The folder here has its new name already. Without this
/// an empty folder that somebody deleted would go up again, and so would a file that stayed here only because this computer did not know that it was deleted.
pub(super) fn deleted_under_new_name(names: &[(String, String)], remote: &mut RemoteIndex) {
    for name in names {
        add_new_name(&mut remote.deleted, &remote.files, name);
        add_new_name(&mut remote.deleted_folders, &remote.folders, name);
    }
}

/// Each delete in the folder `moved` also under the new name, where nothing has that name.
fn add_new_name<T: Clone, E>(deleted: &mut BTreeMap<String, T>, entries: &BTreeMap<String, E>, moved: &(String, String)) {
    let new: Vec<(String, T)> = deleted
        .iter()
        .map(|(key, tomb)| (key, folders::moved(key, std::slice::from_ref(moved)), tomb))
        .filter(|(key, new, _)| *key != new && !entries.contains_key(new) && !deleted.contains_key(new))
        .map(|(_, new, tomb)| (new, tomb.clone()))
        .collect();
    deleted.extend(new);
}

fn not_renamed(here: &str, name: &str, why: &NoPlace) -> Problem {
    let problem = match why {
        NoPlace::Disk(why) => problem_of(name, why),
        NoPlace::OneFolder(_) => Problem::new(Code::NameCollision, name, ""),
        NoPlace::Repository(_) => Problem::new(Code::RepositoryHeld, name, ""),
    };
    let detail = format!(
        "the drive renamed the folder \"{}\" to \"{}\", and it could not be renamed here ({why}); nothing in it is changed here or on the drive until it can",
        names::escaped(here),
        names::escaped(name)
    );
    Problem { detail, ..problem }
}

/// Takes a folder that waits for its new name out of the pass, under all its names and on both sides: nothing of it is sent, brought or deleted.
pub(super) fn wait(waiting: &Waiting, sides: Sides<'_>, frozen: &mut BTreeSet<String>, report: &mut SyncReport) {
    let Sides { scan, base, base_folders, remote, .. } = sides;
    let on_drive = remote.files.keys().chain(remote.folders.keys());
    let all = on_drive.chain(base.keys()).chain(base_folders.keys()).chain(scan.files.keys()).chain(&scan.dirs);
    frozen.extend(all.filter(|key| waiting.names.iter().any(|name| *key == name || is_in(name, key))).cloned());
    frozen.extend(waiting.names.iter().cloned());
    report.tell_problem(waiting.problem.clone());
}

fn is_in(folder: &str, key: &str) -> bool {
    key.strip_prefix(folder).is_some_and(|rest| rest.starts_with('/'))
}

/// Takes the folder `asked` of the drive out of the pass, on both sides, and says so for each of its files.
pub(super) fn hold(other: &OtherName, sides: Sides<'_>, frozen: &mut BTreeSet<String>, report: &mut SyncReport) {
    let OtherName { asked, here } = other;
    let why = names::one_folder(asked, here.as_deref());
    let mut has_files = false;
    for key in sides.remote.files.keys().filter(|key| is_in(asked, key)) {
        has_files = true;
        if frozen.insert(key.clone()) {
            report.tell(Code::NameCollision, key, why.clone());
        }
    }
    // a folder with no file has the line itself
    if frozen.insert(asked.clone()) && !has_files {
        report.tell(Code::NameCollision, asked, why);
    }
    let folders = sides.remote.folders.keys().chain(sides.base_folders.keys());
    frozen.extend(folders.chain(sides.base.keys()).filter(|key| *key == asked || is_in(asked, key)).cloned());
    let Some(here) = here else { return };
    // Earlier versions brought the files of both folders here. One that came from the other folder is no new file of this one, so it does not go up.
    let came_here = |key: &String| key.strip_prefix(asked.as_str()).filter(|rest| rest.starts_with('/')).map(|rest| format!("{here}{rest}"));
    let files = sides.base.iter().filter(|(_, entry)| !entry.cloud_only).filter_map(|(key, _)| came_here(key));
    let is_new = |key: &String| sides.scan.files.contains_key(key) && !sides.base.contains_key(key) && !sides.remote.files.contains_key(key);
    for key in files.filter(is_new) {
        if frozen.insert(key.clone()) {
            let (asked, here) = (names::escaped(asked), names::escaped(here));
            let why = format!("it came from the folder \"{asked}\" of the drive, which this disk takes for \"{here}\"; it stays here, and changes to it do not go to the drive");
            report.tell(Code::NameCollision, &key, why);
        }
    }
    let is_new = |key: &String| sides.scan.dirs.contains(key) && !sides.base_folders.contains_key(key) && !sides.remote.folders.contains_key(key);
    frozen.extend(sides.base_folders.keys().filter_map(came_here).filter(is_new));
    if sides.is_backup {
        return;
    }
    // A file that went from this folder to the other one on the drive does not come here again. So the one that is here stays, and so does its entry when it is
    // in the cloud only. One that the person changed goes up as before.
    let went_over = |key: &str, entry: &BaseEntry| {
        let there = key.strip_prefix(here.as_str()).and_then(|rest| sides.remote.files.get(&format!("{asked}{rest}")));
        let is_as_it_was = entry.cloud_only || sides.scan.files.get(key).is_some_and(|file| file.hash == entry.hash);
        is_as_it_was && !sides.remote.files.contains_key(key) && there.is_some_and(|there| there.hash == entry.hash)
    };
    for (key, _) in sides.base.iter().filter(|(key, entry)| is_in(here, key) && went_over(key, entry)) {
        frozen.insert(key.clone());
        // An empty folder does not go to the drive for it.
        let folders = key.match_indices('/').map(|(at, _)| &key[..at]);
        frozen.extend(folders.filter(|folder| is_in(here, folder) && !sides.remote.folders.contains_key(*folder)).map(str::to_string));
    }
}

#[cfg(test)]
#[path = "one_folder_test.rs"]
mod tests;
