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
//! that thread ([`SiteUser::put_on`]). Such a thread keeps the group of the runner and has no walls, so it still reads the files of the versions of all sites:
//! what works in the folder of a site goes through no link there ([`azul_storage::beneath::theirs`]).
//!
//! A folder from before, or one that a backup brought back, belongs to the runner. It goes to the site with everything in it before the next process starts
//! ([`SiteUser::folder`]).
//!
//! **The way back.** A runner without a range does not start while a folder belongs to a site ([`Users::open`]): its apps could not read their own data. The
//! update of azproxy lets the runner give the folders back ([`give_back`]) before it goes back to such a runner.

use std::{
    collections::BTreeMap,
    fs, io,
    marker::PhantomData,
    os::unix::{
        ffi::OsStrExt,
        fs::{MetadataExt, PermissionsExt},
    },
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
};

use rustix::fs::{AtFlags, FileType, Mode, OFlags};

use crate::{
    mounts::make_private_dir,
    range::{self, Began, Numbers},
    unit::PLACES,
    words,
};

/// The file with the numbers, in the home of the runner.
static FILE: &str = "users";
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
    /// A sentence for a list that is there and cannot be read, and for a runner without a range whose home has folders of sites.
    pub fn open(home: &Path, began: Began) -> Result<Users, String> {
        match began {
            Began::AsOne => one_for_all(home).map(|()| Users::One),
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
        let last = sites.values().copied().chain(folders(home).map(|(_, owner)| owner).filter(|owner| numbers.has(*owner))).max().unwrap_or(numbers.first);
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
    // All apps are in the group of the runner, and none has to know which sites there are.
    new.set_permissions(fs::Permissions::from_mode(0o600))?;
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

/// What lies where the folders of the sites are in `home`, with its owner.
fn folders(home: &Path) -> impl Iterator<Item = (PathBuf, u32)> + '_ {
    let inside = |path: &Path| fs::read_dir(path).into_iter().flatten().flatten().map(|entry| entry.path()).collect::<Vec<PathBuf>>();
    let down = move |(place, steps): (&str, usize)| (0..steps).fold(vec![home.join(place)], |above, _| above.iter().flat_map(|path| inside(path)).collect());
    PLACES.into_iter().flat_map(down).filter_map(|path| fs::metadata(&path).ok().map(|meta| (path, meta.uid())))
}

/// Whether one user for all sites can read what is in `home`: no folder belongs to the user of a site. A home that is not there yet is fine.
///
/// # Errors
///
/// A sentence that names a folder of a site, and what to do.
pub fn one_for_all(home: &Path) -> Result<(), String> {
    let (runner, group) = match fs::metadata(home) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        meta => meta.map(|meta| (meta.uid(), meta.gid())).map_err(|error| format!("{}: {error}", home.display()))?,
    };
    let Some((folder, owner)) = folders(home).find(|(_, owner)| range::is_of_a_site(*owner)) else { return Ok(()) };
    // The slash at the end leads to the folder on another disk when a link stands in its place. Only what belongs to the user of a site changes.
    let places: Vec<String> = PLACES.iter().map(|(place, steps)| format!("{place}/{}", "*/".repeat(*steps))).collect();
    let (first, last) = range::OF_SITES;
    Err(format!(
        "{} belongs to the user {owner}: this server gave each site a user of its own, and now azrun has no range of users. Allow it again, or let all sites have one user: stop azrun, and give it the folders in a shell of root with: cd {} && find {} -uid +{} -uid -{} -exec chown -h {runner}:{group} {{}} +",
        folder.display(),
        home.display(),
        places.join(" "),
        first - 1,
        last + 1
    ))
}

/// Gives everything in `home` that belongs to a user of the range back to the runner, and says how much that was. The runner does it with the rights that it
/// has in its range, so the kernel refuses a file of anybody else. The caller holds the home ([`crate::leftover::claim`]), so no runner and no app works there.
///
/// Here a folder goes before what is in it, the other way round than in [`SiteUser::folder`]. So at every moment a folder that belongs to a site has only files
/// of the site in it, and both ways go on from where this was stopped.
///
/// # Errors
///
/// A sentence with the first thing that could not be given back. All others have been.
pub fn give_back(home: &Path, numbers: Numbers) -> Result<u64, String> {
    let mut back = Back { numbers, given: 0, left: 0, first: None };
    for (path, _) in folders(home) {
        // A link in the place of the folder is one of the administrator, for a folder on another disk.
        match rustix::fs::stat(&path) {
            Ok(stat) => back.take(rustix::fs::CWD, path.as_os_str(), &stat, OFlags::empty(), &path, DEEPEST),
            Err(error) => back.leave(&path, &error.into()),
        }
    }
    match back.first {
        None => Ok(back.given),
        Some(first) => Err(format!("{} files or folders of the sites could not be given back, for example {first}", back.left)),
    }
}

/// What [`give_back`] did so far.
struct Back {
    numbers: Numbers,
    given: u64,
    left: u64,
    first: Option<String>,
}

impl Back {
    /// Gives back what `name` is in the open folder `above`, and then what is in it. `links` is `NOFOLLOW` where an app may have put a link.
    fn take(&mut self, above: rustix::fd::BorrowedFd<'_>, name: &std::ffi::OsStr, stat: &rustix::fs::Stat, links: OFlags, path: &Path, deeper: usize) {
        if self.numbers.has(stat.st_uid) {
            let (user, group) = (rustix::process::Uid::from_raw(self.numbers.user), rustix::process::Gid::from_raw(self.numbers.group));
            let at = if links.contains(OFlags::NOFOLLOW) { AtFlags::SYMLINK_NOFOLLOW } else { AtFlags::empty() };
            if let Err(error) = rustix::fs::chownat(above, name, Some(user), Some(group), at) {
                return self.leave(path, &error.into());
            }
            self.given += 1;
        } else if stat.st_uid != self.numbers.user {
            // It never belonged to a site, for example a file that the administrator put there.
            return;
        }
        if FileType::from_raw_mode(stat.st_mode) != FileType::Directory {
            return;
        }
        if deeper == 0 {
            return self.leave(path, &io::Error::other("the folders in it lie too deep in each other"));
        }
        // It belongs to the runner by now, so the runner may look into it.
        let entries = rustix::fs::openat(above, name, OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC | links, Mode::empty()).and_then(|folder| Ok((rustix::fs::Dir::read_from(&folder)?, folder)));
        let (entries, folder) = match entries {
            Ok(entries) => entries,
            Err(error) => return self.leave(path, &error.into()),
        };
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => return self.leave(path, &error.into()),
            };
            if [c".", c".."].contains(&entry.file_name()) {
                continue;
            }
            let name = std::ffi::OsStr::from_bytes(entry.file_name().to_bytes());
            let path = path.join(name);
            match rustix::fs::statat(&folder, name, AtFlags::SYMLINK_NOFOLLOW) {
                Ok(stat) => self.take(rustix::fd::AsFd::as_fd(&folder), name, &stat, OFlags::NOFOLLOW, &path, deeper - 1),
                Err(error) => self.leave(&path, &error.into()),
            }
        }
    }

    fn leave(&mut self, path: &Path, error: &io::Error) {
        self.left += 1;
        // An app chose the name, which may hold the end of a line: written like this it stays one line.
        self.first.get_or_insert_with(|| format!("{path:?}: {error}"));
    }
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
        let owner = || fs::metadata(path).map(|meta| meta.uid());
        match owner().map_err(wrong)? {
            owner if owner == user => Ok(()),
            owner if owner == runner => match give(path, user, group) {
                // Another call gave the same folder at the same time, and was ready first.
                Err(_) if owner().is_ok_and(|owner| owner == user) => Ok(()),
                given => given.map_err(wrong),
            },
            owner => Err(format!("{} belongs to the user {owner}, and the user of this site is {user}. When the folder is the one of this site, give it to the site as root: chown -R {user}:{group} {}", path.display(), path.display())),
        }
    }

    /// Takes the folder at `path` away, with everything in it. The folder above it belongs to the runner. A link in its place goes, and what it leads to stays.
    ///
    /// # Errors
    ///
    /// The error of the file system.
    pub fn remove(self, path: &Path) -> io::Result<()> {
        let there = match fs::symlink_metadata(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            there => there?,
        };
        if there.is_symlink() {
            return fs::remove_file(path);
        }
        let SiteUser::Own { user, group } = self else { return fs::remove_dir_all(path) };
        if there.uid() != user {
            give(path, user, group)?;
        }
        {
            let _as = self.put_on()?;
            for entry in fs::read_dir(path)? {
                let entry = entry?;
                if entry.file_type()?.is_dir() { fs::remove_dir_all(entry.path()) } else { fs::remove_file(entry.path()) }?;
            }
        }
        // The folder above it belongs to the runner, so the runner takes the empty one away, and does not open it for that: it is closed to the runner.
        fs::remove_dir(path)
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

/// Gives the folder at `top` and everything in it away. Each folder goes after what is in it: a folder that belongs to `user` already is done, so when this is
/// stopped on the way, the next start goes on from there.
fn give(top: &Path, user: u32, group: u32) -> io::Result<()> {
    // A link in the place of the folder is one of the administrator, for a folder on another disk.
    let folder = rustix::fs::open(top, OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC, Mode::empty())?;
    give_inside(&folder, top, user, group, DEEPEST)?;
    std::os::unix::fs::fchown(&folder, Some(user), Some(group))
}

/// `path` is only for what is said.
fn give_inside(folder: &impl rustix::fd::AsFd, path: &Path, user: u32, group: u32, deeper: usize) -> io::Result<()> {
    let to = |name: &std::ffi::CStr| rustix::fs::chownat(folder, name, Some(rustix::process::Uid::from_raw(user)), Some(rustix::process::Gid::from_raw(group)), AtFlags::SYMLINK_NOFOLLOW);
    for entry in rustix::fs::Dir::read_from(folder)? {
        let entry = entry?;
        let name = entry.file_name();
        if [c".", c".."].contains(&name) {
            continue;
        }
        let stat = rustix::fs::statat(folder, name, AtFlags::SYMLINK_NOFOLLOW)?;
        let path = path.join(std::ffi::OsStr::from_bytes(name.to_bytes()));
        if stat.st_uid != user && stat.st_uid != rustix::process::getuid().as_raw() {
            // For example a file that an administrator copied there as root. The site sees it as it saw it before.
            eprintln!("azrun: {path:?} belongs neither to azrun nor to its site, and stays so: when the site has to change it, give it to the user {user} as root");
            continue;
        }
        match FileType::from_raw_mode(stat.st_mode) {
            // The runner may not even look into it any more.
            FileType::Directory if stat.st_uid == user => continue,
            FileType::Directory if deeper == 0 => return Err(io::Error::other("the folders in it lie too deep in each other")),
            FileType::Directory => {
                let given = rustix::fs::openat(folder, name, OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC, Mode::empty())
                    .map_err(io::Error::from)
                    .and_then(|inner| give_inside(&inner, &path, user, group, deeper - 1));
                match given {
                    // Another call gave it meanwhile.
                    Err(_) if rustix::fs::statat(folder, name, AtFlags::SYMLINK_NOFOLLOW).is_ok_and(|stat| stat.st_uid == user) => continue,
                    given => given?,
                }
            }
            // A file with a second name: the other one may lie in the folder of another site, and would go with it.
            FileType::RegularFile if stat.st_nlink > 1 && stat.st_uid != user => {
                eprintln!("azrun: {path:?} has a second name in another folder, so it does not go to the user {user} of its site, and the site may not be able to use it: copy it, and put the copy in its place");
                continue;
            }
            _ => {}
        }
        to(name)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "users_test.rs"]
mod tests;
