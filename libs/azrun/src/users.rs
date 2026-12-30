//! Which user the processes and the files of a site have.
//!
//! With a range ([`crate::range`]) each site has a number of its own. Its processes run as that user, and its folders belong to it: a process that got out of
//! its engine, and past the walls of the kernel, reads, changes and ends no more than what is of its own site.
//!
//! **A number is for one site, for ever.** It stands in the file `users` of the home, a line `1965883394 blog.example` for each site, before the first
//! process or file has it. The line stays when the site goes. When the home comes back from an older backup, the numbers that own a folder in it count as
//! given too. The runner does not start with a file that it cannot read, and a site after the last number of the range is refused by name.
//!
//! **What belongs to whom.** To the site: its kept folders (`mounts/SITE/NAME`), the replaced files of them, the folders of its previews, and the two folders
//! of a running version (`own` and `given`). To the runner: everything else, for example the folders above these, and the logs, which no app reads. The files of the versions belong to the
//! proxy, and all apps are in the group that may read them; Landlock is what keeps an app to its own version there.
//!
//! The runner has no right to pass over the owner of a file. Where it reads or changes something of a site it does so as the site, for that moment and on
//! that thread ([`SiteUser::put_on`]). So a link that an app made leads the runner only to what the app reaches itself.
//!
//! A folder from before, or one that a backup brought back, belongs to the runner. It goes to the site with everything in it before the next process starts
//! ([`SiteUser::folder`]).

use std::{
    collections::BTreeMap,
    fs, io,
    marker::PhantomData,
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
};

use rustix::fs::{AtFlags, FileType, Mode, OFlags};

use crate::{
    mounts::make_private_dir,
    range::{Began, Numbers},
    words,
};

/// The file with the numbers, in the home of the runner.
static FILE: &str = "users";
/// The folders of the home in which a folder of a site lies two steps down.
static PLACES: [&str; 3] = ["mounts", "old", "previews"];
/// The folder of the logs of all sites, for the runner alone.
static LOGS: &str = "logs";
/// The most folders in each other that are given away, as in [`azul_storage::beneath::theirs::DEEPEST`].
const DEEPEST: usize = 128;

/// The users of the sites.
#[derive(Debug)]
pub enum Users {
    /// Every site has the user of the runner.
    One,
    Each(Each),
}

/// A range, and which site has which number.
#[derive(Debug)]
pub struct Each {
    numbers: Numbers,
    file: PathBuf,
    given: Mutex<Given>,
}

#[derive(Debug)]
struct Given {
    sites: BTreeMap<String, u32>,
    /// The first number that nobody ever had, counted from the first one of the range.
    next: u32,
}

impl Users {
    /// The users as the runner began. `home` is there already, and nobody else works in it ([`crate::leftover::claim`]).
    ///
    /// # Errors
    ///
    /// A sentence for a list that is there and cannot be read.
    pub fn open(home: &Path, began: Began) -> Result<Users, String> {
        match began {
            Began::AsOne => Ok(Users::One),
            Began::With(numbers) => Each::open(home, numbers).map(Users::Each),
        }
    }

    /// The word for the state of the runner.
    pub fn word(&self) -> words::Users {
        match self {
            Users::One => words::Users::One,
            Users::Each(_) => words::Users::Each,
        }
    }

    /// The user of a site. A new site gets the next number, which is written down first.
    ///
    /// # Errors
    ///
    /// A sentence when no number is left, or the list cannot be written.
    pub fn of(&self, site: &str) -> Result<SiteUser, String> {
        match self {
            Users::One => Ok(SiteUser::Runner),
            Users::Each(each) => each.of(site).map(|number| SiteUser::Own { user: number, group: number }),
        }
    }

    /// The user of the process that compiles a runtime for all sites: the first number, which no site gets. Its files are for the group of the runner, so
    /// each app reads them, and none changes them.
    pub fn compiler(&self) -> SiteUser {
        match self {
            Users::One => SiteUser::Runner,
            Users::Each(each) => SiteUser::Own { user: each.numbers.first, group: each.numbers.group },
        }
    }

    /// Whether `user` is one that a site has: such a caller is an app, whatever its process says.
    #[must_use]
    pub fn is_of_a_site(&self, user: u32) -> bool {
        match self {
            Users::One => false,
            Users::Each(each) => each.numbers.has(user),
        }
    }
}

impl Each {
    fn open(home: &Path, numbers: Numbers) -> Result<Each, String> {
        let file = home.join(FILE);
        let sites = match fs::read_to_string(&file) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => BTreeMap::new(),
            text => read_list(&text.map_err(|error| format!("{}: {error}", file.display()))?, numbers).map_err(|why| format!("{}: {why}", file.display()))?,
        };
        close(&home.join(LOGS)).map_err(|error| format!("{}: {error}", home.join(LOGS).display()))?;
        // the first number is the one of the compiler
        let last = sites.values().copied().chain(owners(home).filter(|owner| numbers.has(*owner))).max().unwrap_or(numbers.first);
        Ok(Each { numbers, file, given: Mutex::new(Given { sites, next: last - numbers.first + 1 }) })
    }

    fn of(&self, site: &str) -> Result<u32, String> {
        let mut given = self.given.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(number) = given.sites.get(site) {
            return Ok(*number);
        }
        if given.next >= self.numbers.count {
            return Err(format!("{site} gets no user of its own: each of the {} numbers for the sites of this server was given to a site already", self.numbers.count - 1));
        }
        let number = self.numbers.first + given.next;
        given.sites.insert(site.to_string(), number);
        // Also when the list is not written: it may stand on the disk, and a number that nobody has is no harm.
        given.next += 1;
        let text: String = given.sites.iter().map(|(site, number)| format!("{number} {site}\n")).collect();
        if let Err(error) = write_whole(&self.file, &text) {
            given.sites.remove(site);
            return Err(format!("{site} gets no user of its own: {}: {error}", self.file.display()));
        }
        Ok(number)
    }
}

/// The list as it stands in the file. A line that is no number of the range and a site, a site twice or a number twice is an error of the whole list: with a
/// part of it a number could go to a second site.
fn read_list(text: &str, numbers: Numbers) -> Result<BTreeMap<String, u32>, String> {
    let mut sites = BTreeMap::new();
    let mut given = std::collections::BTreeSet::new();
    if !text.is_empty() && !text.ends_with('\n') {
        return Err("the list of the users of the sites does not end with a whole line".to_string());
    }
    for (at, line) in text.lines().enumerate() {
        let wrong = |why: &str| format!("line {} of the list of the users of the sites: {why}", at + 1);
        let (number, site) = line.split_once(' ').ok_or_else(|| wrong("a number and a site are wanted"))?;
        let number: u32 = number.parse().map_err(|_| wrong("this is no number"))?;
        if !numbers.has(number) || number == numbers.first {
            return Err(wrong("this number is not one for a site of this runner"));
        }
        if site.is_empty() || !given.insert(number) || sites.insert(site.to_string(), number).is_some() {
            return Err(wrong("this site or this number is there twice"));
        }
    }
    Ok(sites)
}

/// Writes a file so that it is the old one or the new one, also when the machine is switched off meanwhile.
fn write_whole(file: &Path, text: &str) -> io::Result<()> {
    let part = file.with_extension("new");
    let mut new = fs::File::create(&part)?;
    io::Write::write_all(&mut new, text.as_bytes())?;
    new.sync_all()?;
    fs::rename(&part, file)?;
    fs::File::open(file.parent().unwrap_or(file))?.sync_all()
}

/// Makes a folder that no app may go into: all apps are in the group of the runner, and this one is not for the group.
fn close(folder: &Path) -> io::Result<()> {
    make_private_dir(folder)?;
    fs::set_permissions(folder, fs::Permissions::from_mode(0o700))
}

/// The owners of the folders of the sites in `home`.
fn owners(home: &Path) -> impl Iterator<Item = u32> {
    let inside = |path: &Path| fs::read_dir(path).into_iter().flatten().flatten().map(|entry| entry.path()).collect::<Vec<PathBuf>>();
    let sites: Vec<PathBuf> = PLACES.iter().flat_map(|place| inside(&home.join(place))).collect();
    sites.into_iter().flat_map(move |site| inside(&site)).filter_map(|folder| fs::metadata(folder).ok()).map(|meta| meta.uid())
}

/// The user of the processes and the files of a site.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum SiteUser {
    /// The one of the runner.
    Runner,
    /// One of the range.
    Own { user: u32, group: u32 },
}

/// This thread works with files as somebody else as long as this is there.
#[derive(Debug)]
#[must_use]
pub struct PutOn {
    before: Option<(u32, u32)>,
    /// It is about the thread that made it, so it does not go to another one.
    _here: PhantomData<*const ()>,
}

impl SiteUser {
    /// From here on this thread opens, makes and removes files as this user, until the value is dropped. Other threads go on as before, and a process that is
    /// started meanwhile is not concerned.
    ///
    /// # Errors
    ///
    /// The runner has no right to it. Nothing may be done with files of the site then.
    pub fn put_on(self) -> io::Result<PutOn> {
        let before = match self {
            SiteUser::Runner => None,
            SiteUser::Own { user, group } => Some(crate::sys::work_as(user, group)?),
        };
        Ok(PutOn { before, _here: PhantomData })
    }

    /// Makes the folder at `path` when it is missing, and gives it to this user. The folders above it belong to the runner. One that belonged to the runner
    /// goes to the user with everything in it.
    ///
    /// # Errors
    ///
    /// A sentence for a folder of somebody else, and for what the file system refuses.
    pub fn folder(self, path: &Path) -> Result<(), String> {
        let wrong = |error: io::Error| format!("{}: {error}", path.display());
        make_private_dir(path).map_err(wrong)?;
        let SiteUser::Own { user, group } = self else { return Ok(()) };
        let runner = rustix::process::getuid().as_raw();
        match fs::metadata(path).map_err(wrong)?.uid() {
            owner if owner == user => Ok(()),
            owner if owner == runner => give(path, user, group).map_err(wrong),
            owner => Err(format!("{} belongs to the user {owner}, and the user of this site is {user}. When the folder is the one of this site, give it to the site as root: chown -R {user}:{group} {}", path.display(), path.display())),
        }
    }

    /// Takes the folder at `path` away, with everything in it. The folder above it belongs to the runner.
    ///
    /// # Errors
    ///
    /// The error of the file system.
    pub fn remove(self, path: &Path) -> io::Result<()> {
        if let SiteUser::Own { .. } = self {
            let _as = self.put_on()?;
            for entry in fs::read_dir(path).into_iter().flatten() {
                let entry = entry?;
                if entry.file_type()?.is_dir() { fs::remove_dir_all(entry.path()) } else { fs::remove_file(entry.path()) }?;
            }
        }
        match fs::remove_dir_all(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            done => done,
        }
    }
}

impl Drop for PutOn {
    fn drop(&mut self) {
        let Some((user, group)) = self.before else { return };
        if crate::sys::work_as(user, group).is_err() {
            // The thread would go on as a site and serve another one.
            eprintln!("azrun: a thread does not get its own user back; azrun ends here and starts anew");
            std::process::abort();
        }
    }
}

/// Gives the folder at `top` and everything in it away, the folder itself last: when this is stopped on the way, the next start begins again.
fn give(top: &Path, user: u32, group: u32) -> io::Result<()> {
    // A link in the place of the folder is one of the administrator, for a folder on another disk.
    let folder = rustix::fs::open(top, OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC, Mode::empty())?;
    give_inside(&folder, user, group, DEEPEST)?;
    std::os::unix::fs::fchown(&folder, Some(user), Some(group))
}

fn give_inside(folder: &impl rustix::fd::AsFd, user: u32, group: u32, deeper: usize) -> io::Result<()> {
    let to = |name: &std::ffi::CStr| rustix::fs::chownat(folder, name, Some(rustix::process::Uid::from_raw(user)), Some(rustix::process::Gid::from_raw(group)), AtFlags::SYMLINK_NOFOLLOW);
    for entry in rustix::fs::Dir::read_from(folder)? {
        let entry = entry?;
        let name = entry.file_name();
        if [c".", c".."].contains(&name) {
            continue;
        }
        let stat = rustix::fs::statat(folder, name, AtFlags::SYMLINK_NOFOLLOW)?;
        match FileType::from_raw_mode(stat.st_mode) {
            FileType::Directory if deeper == 0 => return Err(io::Error::other("the folders in it lie too deep in each other")),
            FileType::Directory => {
                let inner = rustix::fs::openat(folder, name, OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC, Mode::empty())?;
                give_inside(&inner, user, group, deeper - 1)?;
            }
            // A file with a second name: the other one may lie in the folder of another site, and would go with it.
            FileType::RegularFile if stat.st_nlink > 1 => continue,
            _ => {}
        }
        to(name)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "users_test.rs"]
mod tests;
