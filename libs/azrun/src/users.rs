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
//! **The crossing.** On a server whose sites had one user together, their folders belong to the runner. They go to their sites late, and only one way:
//!
//! 1. The runner finds such folders and no file `users`: it is before the crossing. It starts no site and touches no folder of one. It runs a small site of
//!    its own ([`crate::trial`]), which shows that the range, the walls and the engine work here.
//! 2. The update asks how that went. When it went well, the update makes the call `cross`, and the runner writes the file `users`, still empty: this is the
//!    mark. Until then the runner of before can come back, and it finds everything as it was.
//! 3. The proxy announces its sites again and again. At the first announcement after the mark a site gets its number, then its folders, and then it starts
//!    ([`Users::of`]).
//!
//! The folders of one site are looked at as a whole before the first of them changes its owner. A file of somebody else among them, for example one of root,
//! keeps this site down, with the reason in the state of the runner. The other sites run. A stop in the middle leaves a folder that belongs to the site only
//! when all in it does, so the next start goes on from there.
//!
//! A home without a folder of a site gets the mark at once. After the mark a runner without a range does not start there: it could not read the folders.

use std::{
    collections::BTreeMap,
    fmt, fs, io,
    marker::PhantomData,
    os::unix::{
        ffi::OsStrExt,
        fs::{MetadataExt, PermissionsExt},
    },
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use rustix::fs::{AtFlags, FileType, Mode, OFlags};

use crate::{
    mounts::{make_private_dir, of_app},
    range::{self, Began, Numbers},
    unit::PLACES,
    words::{self, KeptOut},
};

/// The file with the numbers, in the home of the runner.
static FILE: &str = "users";
/// The folder of the logs of all sites, for the runner alone.
static LOGS: &str = "logs";
/// The most folders in each other that are given away, as in [`azul_storage::beneath::theirs::DEEPEST`].
const DEEPEST: usize = 128;

/// How long the reason why a site is kept out holds before its folders are looked at again. The proxy announces such a site every few seconds, and a look at
/// a large folder takes a while.
const LOOK_AGAIN: Duration = Duration::from_secs(300);
/// The number that the kernel shows for each user and each group that is not in the range (`/proc/sys/kernel/overflowuid`).
const NOT_IN_THE_RANGE: u32 = 65_534;
/// The folders of [`PLACES`] that the runner before the crossing made for a site. The others are of the runner itself, for example the compiled runtimes.
static OF_SITES: [&str; 4] = ["mounts", "old", "previews", "apps"];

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
    home: PathBuf,
    given: Mutex<Given>,
}

#[derive(Debug)]
struct Given {
    side: Side,
    sites: BTreeMap<String, u32>,
    /// The first number that nobody ever had, counted from the first one of the range.
    next: u32,
    /// How the folders of a site stand, for the sites that were asked for since the start.
    folders: BTreeMap<String, Folders>,
}

/// Where a server is in the crossing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    /// The folders belong to the runner, and stay so.
    Before,
    /// The mark is there.
    After,
}

#[derive(Clone, Debug)]
enum Folders {
    /// A call gives them to the site now.
    OnTheWay,
    OfTheSite,
    /// They stay as they are, and the site is down.
    KeptOut { why: String, since: Instant },
}

/// Why a site has no user now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoUser {
    /// No site starts here before the crossing.
    BeforeTheCrossing,
    /// Another call gives the folders of this site to its user.
    OnTheWay(String),
    /// Something is in the way of this one site.
    Refused(String),
}

impl fmt::Display for NoUser {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NoUser::BeforeTheCrossing => out.write_str("azrun starts no site yet: this server goes over to a user for each site, and the update that does it has not ended. When none runs, start it again: azproxy update"),
            NoUser::OnTheWay(site) => write!(out, "the folders of {site} are given to a user of their own: it starts in a moment"),
            NoUser::Refused(why) => out.write_str(why),
        }
    }
}

impl Users {
    /// The users as the runner began. `home` is there already, and nobody else works in it ([`crate::leftover::claim`]).
    ///
    /// # Errors
    ///
    /// A sentence for a list that is there and cannot be read, and for a runner without a range whose home has a list or folders of sites.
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

    /// The user of a site, whose folders belong to it when this returns. A new site gets the next number, which is written down first.
    ///
    /// # Errors
    ///
    /// Before the crossing; and for this site alone when no number is left, the list cannot be written, or a folder of it cannot go to its user.
    pub fn of(&self, site: &str) -> Result<SiteUser, NoUser> {
        match self {
            Users::One => Ok(SiteUser::Runner),
            Users::Each(each) => each.of(site),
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

    /// The user of the small site of the runner ([`crate::trial`]): the second number, which no other site gets.
    pub fn of_the_trial(&self) -> SiteUser {
        match self {
            Users::One => SiteUser::Runner,
            Users::Each(each) => SiteUser::Own { user: each.numbers.first + 1, group: each.numbers.first + 1 },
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

    /// Whether this server has the crossing before it.
    #[must_use]
    pub fn is_before_the_crossing(&self) -> bool {
        match self {
            Users::One => false,
            Users::Each(each) => match each.given().side {
                Side::Before => true,
                Side::After => false,
            },
        }
    }

    /// Writes the mark: from here on the folders go to their sites. On a server that has it already this changes no file.
    ///
    /// # Errors
    ///
    /// A sentence when the file cannot be written. The server is before the crossing then, as it was.
    pub fn cross(&self) -> Result<(), String> {
        let Users::Each(each) = self else { return Ok(()) };
        let mut given = each.given();
        match given.side {
            Side::After => Ok(()),
            Side::Before => {
                each.write(&given.sites)?;
                given.side = Side::After;
                Ok(())
            }
        }
    }

    /// The sites whose folders could not go to their user, each with the reason.
    pub fn kept_out(&self) -> KeptOut {
        let Users::Each(each) = self else { return KeptOut::default() };
        let given = each.given();
        let sites = given.folders.iter().filter_map(|(site, stand)| match stand {
            Folders::KeptOut { why, .. } => Some((site.clone(), why.clone())),
            Folders::OnTheWay | Folders::OfTheSite => None,
        });
        KeptOut(sites.collect())
    }
}

impl Each {
    fn open(home: &Path, numbers: Numbers) -> Result<Each, String> {
        let file = home.join(FILE);
        close(&home.join(LOGS)).map_err(|error| format!("{}: {error}", home.join(LOGS).display()))?;
        let owners = || folders(home, |_| true).map(|(_, owner)| owner).filter(|owner| numbers.has(*owner));
        let (side, sites) = match fs::read_to_string(&file) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let any = folders(home, |place| OF_SITES.contains(&place)).next().is_some();
                // A folder that has the number of a site: this home had a list, and came back from a backup without it.
                let crossed = owners().any(|owner| owner > numbers.first + 1);
                (if any && !crossed { Side::Before } else { Side::After }, BTreeMap::new())
            }
            text => (Side::After, read_list(&text.map_err(|error| format!("{}: {error}", file.display()))?, numbers).map_err(|why| format!("{}: {why}", file.display()))?),
        };
        let last = sites.values().copied().chain(owners()).max().unwrap_or(numbers.first).max(numbers.first + 1);
        let each = Each { numbers, home: home.to_path_buf(), given: Mutex::new(Given { side, sites, next: last - numbers.first + 1, folders: BTreeMap::new() }) };
        if side == Side::After && !file.exists() {
            let given = each.given();
            each.write(&given.sites)?;
        }
        Ok(each)
    }

    fn given(&self) -> MutexGuard<'_, Given> {
        self.given.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn write(&self, sites: &BTreeMap<String, u32>) -> Result<(), String> {
        let text: String = sites.iter().map(|(site, number)| format!("{number} {site}\n")).collect();
        let file = self.home.join(FILE);
        write_whole(&file, &text).map_err(|error| format!("{}: {error}", file.display()))
    }

    fn of(&self, site: &str) -> Result<SiteUser, NoUser> {
        let user = {
            let mut given = self.given();
            match given.side {
                Side::Before => return Err(NoUser::BeforeTheCrossing),
                Side::After => {}
            }
            let number = self.number(&mut given, site).map_err(NoUser::Refused)?;
            let user = SiteUser::Own { user: number, group: number };
            match given.folders.get(site) {
                Some(Folders::OfTheSite) => return Ok(user),
                Some(Folders::OnTheWay) => return Err(NoUser::OnTheWay(site.to_string())),
                Some(Folders::KeptOut { why, since }) if since.elapsed() < LOOK_AGAIN => return Err(NoUser::Refused(why.clone())),
                Some(Folders::KeptOut { .. }) | None => {}
            }
            given.folders.insert(site.to_string(), Folders::OnTheWay);
            user
        };
        // Without the lock: a large folder takes a while, and the other sites and the state of the runner go on meanwhile.
        let went = user.take(&of_one_site(&self.home, site));
        let stand = match &went {
            Ok(()) => Folders::OfTheSite,
            Err(why) => Folders::KeptOut { why: format!("{site} does not start: {why}"), since: Instant::now() },
        };
        self.given().folders.insert(site.to_string(), stand);
        went.map(|()| user).map_err(|why| NoUser::Refused(format!("{site} does not start: {why}")))
    }

    fn number(&self, given: &mut Given, site: &str) -> Result<u32, String> {
        if let Some(number) = given.sites.get(site) {
            return Ok(*number);
        }
        if given.next >= self.numbers.count {
            return Err(format!("{site} gets no user of its own: each of the {} numbers for the sites of this server was given to a site already", self.numbers.count - 2));
        }
        let number = self.numbers.first + given.next;
        given.sites.insert(site.to_string(), number);
        // Also when the list is not written: it may stand on the disk, and a number that nobody has is no harm.
        given.next += 1;
        if let Err(why) = self.write(&given.sites) {
            given.sites.remove(site);
            return Err(format!("{site} gets no user of its own: {why}"));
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
        if !numbers.has(number) || number < numbers.first + 2 {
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

/// What lies in `home` where the folders of the sites are, with its owner. `wanted` says which of [`PLACES`] are looked at.
fn folders<'a>(home: &'a Path, wanted: impl Fn(&str) -> bool + 'a) -> impl Iterator<Item = (PathBuf, u32)> + 'a {
    let down = move |(place, steps): (&str, usize)| (0..steps).fold(vec![home.join(place)], |above, _| above.iter().flat_map(|path| inside(path)).collect());
    let places = PLACES.into_iter().filter(move |(place, _)| wanted(place));
    // a link is looked at itself
    places.flat_map(down).filter_map(|path| fs::symlink_metadata(&path).ok().map(|meta| (path, meta.uid())))
}

fn inside(folder: &Path) -> Vec<PathBuf> {
    fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path()).collect()
}

/// The folders of one site in `home`. Example: `mounts/blog.example/uploads`, `apps/blog.example/v3/own`.
fn of_one_site(home: &Path, site: &str) -> Vec<PathBuf> {
    let places = PLACES.into_iter().filter(|(place, _)| OF_SITES.contains(place));
    let found = places.flat_map(|(place, steps)| {
        let all = (1..steps).fold(vec![home.join(place).join(site)], |above, _| above.iter().flat_map(|path| inside(path)).collect::<Vec<PathBuf>>());
        // beside the two folders of a running version lie the notes of the runner about its processes
        all.into_iter().filter(move |path| place != "apps" || path.ends_with("own") || path.ends_with("given"))
    });
    found.collect()
}

/// Whether one user for all sites can read what is in `home`: there is no list of users, and no folder belongs to the user of a site. A home that is not
/// there yet is fine.
///
/// # Errors
///
/// A sentence that names the list or a folder of a site, and what to do.
pub fn one_for_all(home: &Path) -> Result<(), String> {
    let (runner, group) = match fs::metadata(home) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        meta => meta.map(|meta| (meta.uid(), meta.gid())).map_err(|error| format!("{}: {error}", home.display()))?,
    };
    let list = home.join(FILE);
    let found = match folders(home, |_| true).find(|(_, owner)| range::is_of_a_site(*owner)) {
        Some((folder, owner)) => format!("{} belongs to the user {owner}", folder.display()),
        None if fs::symlink_metadata(&list).is_ok() => format!("{} is there", list.display()),
        None => return Ok(()),
    };
    // The slash at the end leads into a folder. Only what belongs to the user of a site changes.
    let places: Vec<String> = PLACES.iter().map(|(place, steps)| format!("{place}/{}", "*/".repeat(*steps))).collect();
    let (first, last) = range::OF_SITES;
    Err(format!(
        "{found}: this server gave each site a user of its own, and now azrun has no range of users. Allow it again, or let all sites have one user: stop azrun, and in a shell of root give it the folders and take the list away with: cd {} && find {} -uid +{} -uid -{} -exec chown -h {runner}:{group} {{}} + ; rm {FILE}",
        home.display(),
        places.join(" "),
        first - 1,
        last + 1
    ))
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
    /// goes to the user with everything in it, for example one that came back from a backup.
    ///
    /// # Errors
    ///
    /// A sentence for a link in the place of the folder, for a folder or a file in it that is of somebody else, and for what the file system refuses.
    pub fn folder(self, path: &Path) -> Result<(), String> {
        let wrong = |error: io::Error| format!("{}: {error}", path.display());
        make_private_dir(path).map_err(wrong)?;
        match self {
            // refuses a link, as each later step in the folder does
            SiteUser::Runner => of_app(path).map(drop).map_err(|refused| wrong(refused.into())),
            SiteUser::Own { .. } => self.take(&[path.to_path_buf()]),
        }
    }

    /// Gives these folders to this user, with everything in them: all of them, or none when the look before finds something in the way.
    fn take(self, folders: &[PathBuf]) -> Result<(), String> {
        let SiteUser::Own { user, group } = self else { return Ok(()) };
        let runner = (rustix::process::getuid().as_raw(), rustix::process::getgid().as_raw());
        for round in [Round::Look, Round::Give] {
            let to = Handover { runner, site: (user, group), round };
            for folder in folders {
                to.one(rustix::fs::CWD, folder.as_os_str(), folder, DEEPEST).map_err(|why| why.to_string())?;
            }
        }
        Ok(())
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
        let SiteUser::Own { user, .. } = self else { return fs::remove_dir_all(path) };
        if there.uid() != user {
            self.take(&[path.to_path_buf()]).map_err(io::Error::other)?;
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

/// The two rounds over the folders of a site.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Round {
    /// Looks at everything and changes no file.
    Look,
    Give,
}

/// The folders of the runner on their way to a site.
struct Handover {
    /// The user and the group of the runner.
    runner: (u32, u32),
    site: (u32, u32),
    round: Round,
}

/// Why a file or a folder does not go to a site.
#[derive(Debug)]
enum Stays {
    /// It belongs to neither the runner nor the site.
    OfSomebodyElse { path: PathBuf, user: u32, group: u32 },
    /// It has a second name, which may lie in the folder of another site and would go with it.
    SecondName(PathBuf),
    /// A link lies where the folder of the site has to be.
    Link(PathBuf),
    TooDeep(PathBuf),
    /// The system refuses a step.
    Refused(PathBuf, io::Error),
}

impl fmt::Display for Stays {
    /// An app chose the names, which may hold the end of a line: written with `{:?}` each stays on one line.
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Stays::OfSomebodyElse { path, user, group } => {
                let who = |number: u32| if number == NOT_IN_THE_RANGE { "one that azrun cannot see, for example root".to_string() } else { number.to_string() };
                write!(out, "{path:?} belongs neither to azrun nor to this site. Its user: {}. Its group: {}. As root, ls -ln shows both, and chown -h gives the file to the user and the group azrun", who(*user), who(*group))
            }
            Stays::SecondName(path) => write!(out, "{path:?} has a second name, maybe in the folder of another site: copy it, and put the copy in its place"),
            Stays::Link(path) => write!(out, "{path:?} is a link, and the folder of a site has to be one itself: put the folder there"),
            Stays::TooDeep(path) => write!(out, "the folders in {path:?} lie more than {DEEPEST} deep in each other"),
            Stays::Refused(path, error) => write!(out, "{path:?}: {error}"),
        }
    }
}

impl Handover {
    /// What `name` is in the open folder `above`, and everything in it. A folder goes after what is in it: one that belongs to the site is done, so a
    /// handover that was stopped goes on from there.
    fn one(&self, above: rustix::fd::BorrowedFd<'_>, name: &std::ffi::OsStr, path: &Path, deeper: usize) -> Result<(), Stays> {
        let refused = |error: rustix::io::Errno| Stays::Refused(path.to_path_buf(), error.into());
        let look = || rustix::fs::statat(above, name, AtFlags::SYMLINK_NOFOLLOW).map_err(refused);
        let stat = look()?;
        let kind = FileType::from_raw_mode(stat.st_mode);
        if kind == FileType::Symlink && deeper == DEEPEST {
            return Err(Stays::Link(path.to_path_buf()));
        }
        if stat.st_uid == self.site.0 {
            // The runner may not even look into it any more.
            return Ok(());
        }
        if stat.st_uid != self.runner.0 || ![self.runner.1, self.site.1].contains(&stat.st_gid) {
            return Err(Stays::OfSomebodyElse { path: path.to_path_buf(), user: stat.st_uid, group: stat.st_gid });
        }
        if kind == FileType::RegularFile && stat.st_nlink > 1 {
            return Err(Stays::SecondName(path.to_path_buf()));
        }
        if kind == FileType::Directory {
            match self.inside(above, name, path, deeper) {
                // another call gave it meanwhile
                Err(_) if look().is_ok_and(|stat| stat.st_uid == self.site.0) => return Ok(()),
                gone => gone?,
            }
        }
        match self.round {
            Round::Look => Ok(()),
            Round::Give => {
                let (user, group) = (rustix::process::Uid::from_raw(self.site.0), rustix::process::Gid::from_raw(self.site.1));
                rustix::fs::chownat(above, name, Some(user), Some(group), AtFlags::SYMLINK_NOFOLLOW).map_err(refused)
            }
        }
    }

    fn inside(&self, above: rustix::fd::BorrowedFd<'_>, name: &std::ffi::OsStr, path: &Path, deeper: usize) -> Result<(), Stays> {
        let refused = |error: rustix::io::Errno| Stays::Refused(path.to_path_buf(), error.into());
        if deeper == 0 {
            return Err(Stays::TooDeep(path.to_path_buf()));
        }
        let folder = rustix::fs::openat(above, name, OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC, Mode::empty()).map_err(refused)?;
        for entry in rustix::fs::Dir::read_from(&folder).map_err(refused)? {
            let entry = entry.map_err(refused)?;
            if [c".", c".."].contains(&entry.file_name()) {
                continue;
            }
            let name = std::ffi::OsStr::from_bytes(entry.file_name().to_bytes());
            self.one(rustix::fd::AsFd::as_fd(&folder), name, &path.join(name), deeper - 1)?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "users_test.rs"]
mod tests;
