//! A folder of this computer that is a website already: "Deploy to AzPages" stands where "Package as page" stands for any other folder.
//!
//! The look at the folder is the one of azproxy ([`azlin_sdt::recognise`]), kept small: the names at the top and a few settings files. It runs on
//! a thread of its own, and the window waits for it only for a moment: a disk that sleeps holds nothing up, and its folder is one to package.
//!
//! Deploying is AzWorkspace's: it has the pages, the servers and the rights. AzDrive starts it with the folder (`--deploy`), and a window of
//! AzWorkspace that is open takes it over.
//!
//! On stdout, for scripts: `AZDRIVE_SITE <framework or -> <folder>` for a website that was found, `AZDRIVE_DONE deploy <folder>`.

use std::{
    path::{Path, PathBuf},
    sync::mpsc::{channel, Receiver, RecvTimeoutError, TryRecvError},
    time::Duration,
};

use azlin_sdt::{
    framework::Framework,
    recognise::{recognise, Recognised},
    sitefile,
    treewalk::{walk, WalkLimits, LOOK_WALK},
};
use azul::prelude::*;
use azul_appkit::{
    azlin_config,
    l10n::{t, t_args, Arg, Phrase, Text},
    update,
};

use crate::{
    actions::{self, page_source, sibling_app, Action},
    ui_git, DriveState,
};

/// How long the window waits for a look.
const WAIT: Duration = Duration::from_millis(120);
/// The caps of a look: what lies at the top, and the few folders below it that a framework is known by.
const CAPS: WalkLimits = WalkLimits { max_files: 3_000, max_file_bytes: 4 * 1024 * 1024, max_depth: 3, ..LOOK_WALK };

/// What a folder is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Look {
    /// A website that is made with this framework.
    Site(Framework),
    /// A website by its `azproxy.json`, or one that more than one framework may have made.
    Unnamed,
    /// No website, or nobody could look.
    Other,
}

/// A folder and what it is.
type Seen = (PathBuf, Look);

/// What is known of the open folder and of the selected one.
#[derive(Debug, Default)]
pub(crate) struct Looks {
    open: Option<Seen>,
    selected: Option<Seen>,
    /// A look that takes longer than the window waits. No second one starts beside it.
    late: Option<Receiver<Seen>>,
}

/// Which of the two folders.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Which {
    Open,
    Selected,
}

/// What the folder is. A project deeper in it makes no website of it: a folder of projects is none.
pub(crate) fn look(folder: &Path) -> Look {
    let has_site_file = sitefile::present(folder);
    let at_the_top = match walk(folder, CAPS).map(|tree| recognise(&tree)) {
        Ok(Recognised::Known(project)) if project.folder.is_empty() => Look::Site(project.framework),
        Ok(Recognised::Several(projects)) if projects.iter().any(|project| project.folder.is_empty()) => Look::Unnamed,
        Ok(Recognised::Known(_) | Recognised::Several(_) | Recognised::None(_)) | Err(_) => Look::Other,
    };
    match at_the_top {
        Look::Other if has_site_file => Look::Unnamed,
        found => found,
    }
}

/// The same on a thread, for as long as the window waits.
fn look_within(looks: &mut Looks, folder: PathBuf, wait: Duration) -> Option<Seen> {
    if let Some(late) = &looks.late {
        if matches!(late.try_recv(), Err(TryRecvError::Empty)) {
            return None;
        }
        looks.late = None;
    }
    let (say, heard) = channel();
    let looked = folder.clone();
    std::thread::spawn(move || {
        let found = look(&looked);
        let _ = say.send((looked, found)); // drop: nobody waits any more
    });
    match heard.recv_timeout(wait) {
        Ok(seen) => Some(seen),
        Err(RecvTimeoutError::Timeout) => {
            looks.late = Some(heard);
            None
        }
        Err(RecvTimeoutError::Disconnected) => None,
    }
}

fn see(s: &mut DriveState, which: Which, folder: Option<PathBuf>) {
    let seen = folder.and_then(|folder| look_within(&mut s.website, folder, WAIT));
    if let Some((folder, found)) = &seen {
        match found {
            Look::Site(framework) => println!("AZDRIVE_SITE {} {}", framework.id(), folder.display()),
            Look::Unnamed => println!("AZDRIVE_SITE - {}", folder.display()),
            Look::Other => {}
        }
    }
    match which {
        Which::Open => s.website.open = seen,
        Which::Selected => s.website.selected = seen,
    }
}

/// The window went to another folder, or reads this one again.
pub(crate) fn see_open(s: &mut DriveState) {
    let folder = if s.prefix().trim_matches('/').is_empty() { None } else { ui_git::local_folder(s) };
    see(s, Which::Open, folder);
}

/// The selection changed.
pub(crate) fn see_selected(s: &mut DriveState) {
    let folder = match (s.current_drive(), s.single_selected()) {
        (Some(index), Some(entry)) if entry.is_folder && s.selection.len() == 1 => s.local_dir(index, &entry.key),
        _ => None,
    };
    see(s, Which::Selected, folder);
}

/// What the folder is that "Package as page" would take: the selected one, else the open one.
pub(crate) fn of(s: &DriveState) -> Look {
    let Ok((folder, _)) = page_source(s) else { return Look::Other };
    let looks = &s.website;
    [&looks.selected, &looks.open].into_iter().flatten().find(|(seen, _)| *seen == folder).map_or(Look::Other, |(_, found)| *found)
}

/// A phone starts no other app with a folder.
const STARTS_PROGRAMS: bool = !cfg!(any(target_os = "android", target_os = "ios"));

/// What stands in the menus for the folder: a website is deployed, anything else is packaged. Without AzWorkspace both stand there.
pub(crate) fn entries(s: &DriveState) -> Vec<Action> {
    match of(s) {
        Look::Site(_) | Look::Unnamed if STARTS_PROGRAMS && program().is_some() => vec![Action::DeployToAzPages],
        Look::Site(_) | Look::Unnamed if STARTS_PROGRAMS => vec![Action::DeployToAzPages, Action::PackageAsPage],
        Look::Site(_) | Look::Unnamed | Look::Other => vec![Action::PackageAsPage],
    }
}

/// The label of "Deploy to AzPages", with the framework when it is known.
pub(crate) fn deploy_label(s: &DriveState) -> String {
    match of(s) {
        Look::Site(framework) => t_args("azdrive-menu-deploy-azpages-of", &[("name", Arg::from(framework.name()))]),
        Look::Unnamed | Look::Other => t("azdrive-menu-deploy-azpages"),
    }
}

/// The program of AzWorkspace: the one that is registered in the Azlin folder, else the one beside AzDrive.
fn program() -> Option<PathBuf> {
    let home = FilePath::get_home_dir().into_option().map(|path| PathBuf::from(path.inner.as_str()));
    let config = azlin_config::config_path(std::env::var(azlin_config::CONFIG_VAR).ok().as_deref(), home.as_deref());
    config.as_deref().and_then(Path::parent).and_then(|azlin| update::program_of(azlin, update::MANAGER_KEY)).or_else(|| sibling_app("AzWorkspace"))
}

/// Why the folder cannot be deployed now.
///
/// # Errors
///
/// The key of the words.
pub(crate) fn why_not(s: &DriveState) -> Result<(), &'static str> {
    page_source(s)?;
    match program() {
        Some(_) => Ok(()),
        None => Err("azdrive-why-no-azworkspace"),
    }
}

/// "Deploy to AzPages": AzWorkspace opens its form with the folder.
pub(crate) fn deploy(s: &mut DriveState) {
    let Ok((folder, _)) = page_source(s) else { return };
    let Some(program) = program() else {
        s.error(Text::key("azdrive-why-no-azworkspace"));
        return;
    };
    match std::process::Command::new(program).arg("--deploy").arg(&folder).stdin(std::process::Stdio::null()).spawn() {
        Ok(_child) => {
            println!("AZDRIVE_DONE deploy {}", folder.display());
            s.info(Text::key("azdrive-azworkspace-opens"));
        }
        Err(error) => s.error(Phrase::new("azdrive-azworkspace-failed").arg("detail", error.to_string())),
    }
}

#[cfg(test)]
#[path = "website_folder_test.rs"]
mod website_folder_test;
