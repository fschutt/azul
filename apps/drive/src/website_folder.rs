//! A folder of this computer that is a website already: "Deploy to AzPages" stands where "Package as website" stands for any other folder.
//!
//! The look at the folder is the one of azproxy ([`azlin_sdt::recognise`]), kept small: the names at the top and a few settings files. It runs on
//! a thread of its own, and the window waits for it only for a moment: a disk that sleeps holds nothing up. A look that ends later is taken in
//! when it ends ([`heard`]).
//!
//! Deploying is AzWorkspace's: it has the pages, the servers and the rights. AzDrive starts it with the folder ([`Task`]), and a window of
//! AzWorkspace that is open takes it over. When AzWorkspace ends at once with a failure, the window says so ([`ended`]).
//!
//! The look at the open folder finds its CI jobs too, and whether it is on a page already: the window offers both once ([`crate::offers`]).
//!
//! On stdout, for scripts: `AZDRIVE_SITE <framework or -> <folder>` for a website that was found, `AZDRIVE_ASKED <deploy, rollout or ci> <folder>`
//! when AzWorkspace was started with the folder.

use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    sync::mpsc::{channel, Receiver, RecvTimeoutError},
    time::{Duration, Instant},
};

use azlin_run_program::{Env, NotStarted, Program, Run, Time};
use azlin_sdt::{
    framework::Framework,
    recognise::{recognise, Recognised},
    sitefile,
    treewalk::{walk, WalkLimits, LOOK_WALK},
};
use azul::prelude::{CallbackInfo, RefAny};
use azul_appkit::{
    l10n::{t, t_args, Arg, Phrase, Text},
    websites,
};

use crate::{
    actions::{page_source, Action},
    jobs::Job,
    offers,
    other_app::{azlin_dir, OtherApp},
    page_deploy::PageJob,
    spawn, ui_git, DriveState,
};

/// How long the window waits for the look at the selected folder: its menu may open at once.
const WAIT: Duration = Duration::from_millis(120);
/// The same for the folder that opens. Its files come first.
const NO_WAIT: Duration = Duration::ZERO;
/// The caps of a look: what lies at the top, and the few folders below it that a framework is known by.
const CAPS: WalkLimits = WalkLimits { max_files: 3_000, max_folders: 1_000, max_file_bytes: 4 * 1024 * 1024, max_depth: 3, ..LOOK_WALK };
/// The most looks that run on after the window stopped waiting: a disk that is gone answers none of them.
const MOST_LATE: usize = 4;

/// What a folder is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Look {
    /// A website that is made with this framework.
    Site(Framework),
    /// A website by its `azproxy.json`, or one that more than one framework may have made.
    Unnamed,
    NoWebsite,
    /// The disk gives no list of it.
    Unreadable,
}

/// Whether a folder has CI jobs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Jobs {
    Some,
    None,
}

/// Whether a folder is on a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Live {
    /// AzWorkspace deployed it from this computer, and the page is there.
    Yes,
    No,
}

/// Everything that a look finds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Found {
    pub(crate) look: Look,
    pub(crate) jobs: Jobs,
    pub(crate) live: Live,
}

impl Found {
    /// A folder that is nothing but this.
    pub(crate) const fn only(look: Look) -> Found {
        Found { look, jobs: Jobs::None, live: Live::No }
    }
}

/// What the window knows of a folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Known {
    /// Nobody looked: it is on no disk of this computer, or too many looks run on.
    NotLooked,
    /// The look takes longer than the window waits.
    Looking,
    Seen(Found),
}

impl Known {
    /// What the folder is, as far as the window knows.
    fn look(self) -> Option<Look> {
        match self {
            Known::Seen(found) => Some(found.look),
            Known::NotLooked | Known::Looking => None,
        }
    }
}

/// What is known of the open folder and of the selected one.
#[derive(Debug, Default)]
pub(crate) struct Looks {
    open: Option<(PathBuf, Known)>,
    selected: Option<(PathBuf, Known)>,
    /// The folders of the looks that run on, at most [`MOST_LATE`].
    late: Vec<PathBuf>,
}

impl Looks {
    fn of(&mut self, which: Which) -> &mut Option<(PathBuf, Known)> {
        match which {
            Which::Open => &mut self.open,
            Which::Selected => &mut self.selected,
        }
    }
}

/// Which of the two folders.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Which {
    Open,
    Selected,
}

/// A look that runs on. A worker waits for its end.
#[derive(Debug)]
pub(crate) struct LateLook {
    folder: PathBuf,
    heard: Receiver<Found>,
}

impl LateLook {
    /// Waits until the look ends.
    pub(crate) fn wait(self) -> (PathBuf, Found) {
        let found = self.heard.recv().unwrap_or(Found::only(Look::Unreadable));
        (self.folder, found)
    }
}

/// What the folder is. A project deeper in it makes no website of it: a folder of projects is none. With an `azproxy.json` beside it the folder is one
/// already, and the one project in it says how it is made: Sphinx keeps its pages in `source/`.
pub(crate) fn look(folder: &Path) -> Look {
    let has_site_file = sitefile::present(folder);
    let at_the_top = match walk(folder, CAPS).map(|tree| recognise(&tree)) {
        Ok(Recognised::Known(project)) if project.folder.is_empty() || (has_site_file && project.framework != Framework::StaticHtml) => Look::Site(project.framework),
        Ok(Recognised::Several(projects)) if projects.iter().any(|project| project.folder.is_empty()) => Look::Unnamed,
        Ok(Recognised::Known(_) | Recognised::Several(_) | Recognised::None(_)) => Look::NoWebsite,
        Err(_) => Look::Unreadable,
    };
    match at_the_top {
        Look::NoWebsite | Look::Unreadable if has_site_file => Look::Unnamed,
        found @ (Look::Site(_) | Look::Unnamed | Look::NoWebsite | Look::Unreadable) => found,
    }
}

/// Where the workflows of a repository lie: azci runs those of the first folder that has any.
const CI_FOLDERS: [&str; 3] = [".github/workflows", ".forgejo/workflows", ".gitea/workflows"];
/// The most names of such a folder that are read.
const CI_NAMES: usize = 200;

/// Whether the folder has CI jobs. Only names are read.
pub(crate) fn jobs(folder: &Path) -> Jobs {
    let is_workflow = |path: &Path| path.extension().is_some_and(|end| end == "yml" || end == "yaml");
    let has_one = |place: &&str| std::fs::read_dir(folder.join(place)).into_iter().flatten().take(CI_NAMES).flatten().any(|entry| is_workflow(&entry.path()));
    if CI_FOLDERS.iter().any(has_one) {
        Jobs::Some
    } else {
        Jobs::None
    }
}

/// The whole look at a folder.
fn find(folder: &Path) -> Found {
    let is_live = azlin_dir().and_then(|azlin| websites::host_of(&azlin, folder)).is_some();
    Found { look: look(folder), jobs: jobs(folder), live: if is_live { Live::Yes } else { Live::No } }
}

/// Runs `look` on a thread, and waits for it as long as the window waits. The second value is the look that runs on.
fn look_within(looks: &mut Looks, folder: &Path, wait: Duration, look: fn(&Path) -> Found) -> (Known, Option<LateLook>) {
    if looks.late.iter().any(|late| late == folder) {
        return (Known::Looking, None);
    }
    if looks.late.len() >= MOST_LATE {
        return (Known::NotLooked, None);
    }
    let (say, heard) = channel();
    let looked = folder.to_path_buf();
    std::thread::spawn(move || {
        let _ = say.send(look(&looked)); // drop: the window is closed
    });
    match heard.recv_timeout(wait) {
        Ok(found) => (Known::Seen(found), None),
        Err(RecvTimeoutError::Timeout) => {
            looks.late.push(folder.to_path_buf());
            (Known::Looking, Some(LateLook { folder: folder.to_path_buf(), heard }))
        }
        Err(RecvTimeoutError::Disconnected) => (Known::Seen(Found::only(Look::Unreadable)), None),
    }
}

/// For scripts.
fn print_found(folder: &Path, found: Found) {
    match found.look {
        Look::Site(framework) => println!("AZDRIVE_SITE {} {}", framework.id(), folder.display()),
        Look::Unnamed => println!("AZDRIVE_SITE - {}", folder.display()),
        Look::NoWebsite | Look::Unreadable => {}
    }
}

/// The folder of this computer that is open.
pub(crate) fn open_folder(s: &DriveState) -> Option<PathBuf> {
    folder_of(s, Which::Open)
}

/// The folder of this computer that is open or selected.
fn folder_of(s: &DriveState, which: Which) -> Option<PathBuf> {
    match which {
        // a whole drive is no website
        Which::Open if s.prefix().trim_matches('/').is_empty() => None,
        Which::Open => ui_git::local_folder(s),
        Which::Selected => {
            let entry = s.single_selected().filter(|entry| entry.is_folder && s.selection.len() == 1)?;
            s.local_dir(s.current_drive()?, &entry.key)
        }
    }
}

/// Looks at one of the two folders.
fn see(s: &mut DriveState, which: Which, wait: Duration, look: fn(&Path) -> Found) -> Option<LateLook> {
    let folder = folder_of(s, which);
    let (seen, late) = match folder {
        Some(folder) => {
            let (known, late) = look_within(&mut s.website, &folder, wait, look);
            if let Known::Seen(found) = known {
                print_found(&folder, found);
                if which == Which::Open {
                    offers::came(s, &folder, found);
                }
            }
            (Some((folder, known)), late)
        }
        None => (None, None),
    };
    *s.website.of(which) = seen;
    late
}

fn see_and_wait_on(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, which: Which) {
    let wait = match which {
        Which::Open => NO_WAIT,
        Which::Selected => WAIT,
    };
    if let Some(late) = see(s, which, wait, find) {
        spawn(info, app, s, Job::Page(PageJob::Look(late)));
    }
}

/// The window went to another folder, or reads this one again.
pub(crate) fn see_open(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    offers::moved(s);
    see_and_wait_on(info, app, s, Which::Open);
}

/// The selection changed.
pub(crate) fn see_selected(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    see_and_wait_on(info, app, s, Which::Selected);
}

/// Takes in the look at `folder` that ended late. The folders that found no place beside it are to be looked at now.
fn take_in(looks: &mut Looks, folder: &Path, found: Found) -> Vec<Which> {
    looks.late.retain(|late| late != folder);
    let mut left = Vec::new();
    for which in [Which::Open, Which::Selected] {
        match looks.of(which) {
            Some((seen, known)) if seen == folder => *known = Known::Seen(found),
            Some((_, Known::NotLooked)) => left.push(which),
            Some((_, Known::Looking | Known::Seen(_))) | None => {}
        }
    }
    left
}

/// A look that ran on has ended.
pub(crate) fn heard(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, folder: &Path, found: Found) {
    print_found(folder, found);
    for which in take_in(&mut s.website, folder, found) {
        see_and_wait_on(info, app, s, which);
    }
    offers::came(s, folder, found);
}

/// What is known of the folder that "Package as website" would take: the selected one, else the open one.
pub(crate) fn of(s: &DriveState) -> Known {
    let Ok((folder, _)) = page_source(s) else { return Known::NotLooked };
    let looks = &s.website;
    [&looks.selected, &looks.open].into_iter().flatten().find(|(seen, _)| *seen == folder).map_or(Known::NotLooked, |(_, known)| *known)
}

/// A phone starts no other app with a folder.
const STARTS_PROGRAMS: bool = !cfg!(any(target_os = "android", target_os = "ios"));

/// What the menus offer for a folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Offer {
    /// A website: "Deploy to AzPages".
    Deploy,
    /// A website, and no AzWorkspace on this computer: that entry says why it does nothing, and "Package as website" stands beside it.
    DeployOrPackage,
    /// Any other folder: "Package as website".
    Package,
}

impl Offer {
    pub(crate) fn actions(self) -> Vec<Action> {
        match self {
            Offer::Deploy => vec![Action::DeployToAzPages],
            Offer::DeployOrPackage => vec![Action::DeployToAzPages, Action::PackageAsPage],
            Offer::Package => vec![Action::PackageAsPage],
        }
    }
}

/// What stands in the menus for the folder.
pub(crate) fn offer(s: &DriveState) -> Offer {
    match of(s).look() {
        Some(Look::Site(_) | Look::Unnamed) if !STARTS_PROGRAMS => Offer::Package,
        Some(Look::Site(_) | Look::Unnamed) if program().is_some() => Offer::Deploy,
        Some(Look::Site(_) | Look::Unnamed) => Offer::DeployOrPackage,
        Some(Look::NoWebsite | Look::Unreadable) | None => Offer::Package,
    }
}

/// Whether `/deploy` without a server's name goes to AzWorkspace. A folder that nobody could look at yet goes there too: AzWorkspace looks itself.
pub(crate) fn is_for_azworkspace(s: &DriveState) -> bool {
    match of(s).look() {
        Some(Look::Site(_) | Look::Unnamed) | None => STARTS_PROGRAMS && to_start(s).is_ok(),
        Some(Look::NoWebsite | Look::Unreadable) => false,
    }
}

/// The label of "Deploy to AzPages", with the framework when it is known.
pub(crate) fn deploy_label(s: &DriveState) -> String {
    match of(s).look() {
        Some(Look::Site(framework)) => t_args("azdrive-menu-deploy-azpages-of", &[("name", Arg::from(framework.name()))]),
        Some(Look::Unnamed | Look::NoWebsite | Look::Unreadable) | None => t("azdrive-menu-deploy-azpages"),
    }
}

/// The program of AzWorkspace.
fn program() -> Option<PathBuf> {
    OtherApp::AzWorkspace.program()
}

/// Whether a folder can be handed to AzWorkspace here.
pub(crate) fn can_hand_over() -> bool {
    STARTS_PROGRAMS && program().is_some()
}

/// Why a folder cannot be deployed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NoDeploy {
    /// It is no folder that a page is made from; the key of the words.
    Folder(&'static str),
    NoAzWorkspace,
}

impl NoDeploy {
    /// The key of the words.
    pub(crate) const fn key(self) -> &'static str {
        match self {
            NoDeploy::Folder(key) => key,
            NoDeploy::NoAzWorkspace => "azdrive-why-no-azworkspace",
        }
    }
}

/// The folder and the program that takes it.
fn to_start(s: &DriveState) -> Result<(PathBuf, PathBuf), NoDeploy> {
    let (folder, _) = page_source(s).map_err(NoDeploy::Folder)?;
    program().map(|program| (folder, program)).ok_or(NoDeploy::NoAzWorkspace)
}

/// Why the folder cannot be deployed now.
pub(crate) fn why_not(s: &DriveState) -> Option<NoDeploy> {
    to_start(s).err()
}

/// AzWorkspace that was started with a folder. A worker waits for its end.
#[derive(Debug)]
pub(crate) struct Started {
    ended: Receiver<azlin_run_program::End>,
    folder: PathBuf,
    since: Instant,
}

/// A window of AzWorkspace that is open answers within 5 seconds; a program that runs longer than this has opened its own.
const AT_ONCE: Duration = Duration::from_secs(15);

/// How AzWorkspace ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum End {
    /// The window that is open took the folder.
    Took,
    /// AzWorkspace had its own window, and that is closed now.
    Closed,
    /// The window that is open did not answer.
    NoAnswer,
    FolderGone,
    Failed(Option<i32>),
}

impl Started {
    /// Starts `program` with these words. It stays open when AzDrive ends.
    fn of(program: Program, words: &[&OsStr], folder: PathBuf) -> Result<Started, NotStarted> {
        let (tell, ended) = channel();
        let env = Env::WholeOfThePerson { because: "the person works in it, as if they had opened it themselves" };
        let run = Run::new(program, words, env, Time::NoLimit { because: "the person closes it" });
        // drop: nobody waits for its end any more
        run.leave(move |end| drop(tell.send(end)))?;
        Ok(Started { ended, folder, since: Instant::now() })
    }

    /// Waits until AzWorkspace ends: at once when its window was open already, else when that window is closed.
    pub(crate) fn wait(self) -> End {
        match self.ended.recv() {
            Ok(end) => end_of(end, self.since.elapsed(), &self.folder),
            Err(_) => End::Failed(None),
        }
    }
}

fn end_of(end: azlin_run_program::End, ran: Duration, folder: &Path) -> End {
    if ran > AT_ONCE {
        return End::Closed;
    }
    let code = if let azlin_run_program::End::Code(code) = end { Some(code) } else { None };
    match code {
        Some(0) => End::Took,
        // `azul_appkit::one_program`: the window does not answer
        Some(1) => End::NoAnswer,
        Some(_) if !folder.is_dir() => End::FolderGone,
        code => End::Failed(code),
    }
}

/// What AzWorkspace does with a folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Task {
    /// Its form for a page opens.
    Deploy,
    /// The same, and the new version goes to a share of the visitors first.
    RollOut,
    /// Its CI jobs open.
    Jobs,
}

impl Task {
    /// The switch of AzWorkspace.
    const fn switch(self) -> &'static str {
        match self {
            Task::Deploy => "--deploy",
            Task::RollOut => "--rollout",
            Task::Jobs => "--ci",
        }
    }
}

/// "Deploy to AzPages": AzWorkspace opens its form with the folder.
pub(crate) fn deploy(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    match to_start(s) {
        Ok((folder, program)) => start(info, app, s, Task::Deploy, folder, program),
        Err(why) => s.error(Text::key(why.key())),
    }
}

/// Hands `folder` to AzWorkspace.
pub(crate) fn hand_over(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, task: Task, folder: PathBuf) {
    match program() {
        Some(program) => start(info, app, s, task, folder, program),
        None => s.error(Text::key(NoDeploy::NoAzWorkspace.key())),
    }
}

fn start(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, task: Task, folder: PathBuf, program: PathBuf) {
    match Started::of(Program::file(program), &[OsStr::new(task.switch()), folder.as_os_str()], folder.clone()) {
        Ok(started) => {
            println!("AZDRIVE_ASKED {} {}", task.switch().trim_start_matches('-'), folder.display());
            s.info(Text::key("azdrive-azworkspace-opens"));
            spawn(info, app, s, Job::Page(PageJob::AzWorkspace(started)));
        }
        Err(error) => s.error(Phrase::new("azdrive-azworkspace-failed").arg("detail", error.to_string())),
    }
}

/// The words for an AzWorkspace that ended without taking the folder.
fn trouble(end: End) -> Option<Text> {
    match end {
        End::Took | End::Closed => None,
        End::NoAnswer => Some(Text::key("azdrive-azworkspace-no-answer")),
        End::FolderGone => Some(Text::key("azdrive-azworkspace-folder-gone")),
        End::Failed(code) => Some(Phrase::new("azdrive-azworkspace-failed").arg("detail", code.map_or_else(|| "?".to_string(), |code| code.to_string())).into()),
    }
}

/// AzWorkspace ended.
pub(crate) fn ended(s: &mut DriveState, end: End) {
    if let Some(words) = trouble(end) {
        s.error(words);
    }
}

#[cfg(test)]
#[path = "website_folder_test.rs"]
mod website_folder_test;
