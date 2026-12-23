//! `azproxy workflow write FOLDER`: the workflow with which azci builds a project, and the `azproxy.json` of a project that has none.
//!
//! The text is the one of `azlin_sdt::workflow`, and the window of AzWorkspace calls [`write`] as the command does. Nothing of the project is run
//! here, and no file that is there is changed.

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use azdrive_cli::tools::exit::{self, Failure};
use azlin_sdt::{
    framework::Framework,
    limits::Limits as SdtLimits,
    sitefile,
    sitemeta::Kind as SiteKind,
    workflow::{self, Build, Cannot, ToolVersion},
};
use azul_crypto::{rng::OsRng, Rng};

use super::{
    installs,
    project::{self, refused, Look, Wanted},
    recognise::{recognise, Project, Recognised},
    walk::{self, Tree, LOOK_WALK},
};
use crate::{args::Parsed, cli::say, limits::Limits, packager::site_of};

/// What was written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Written {
    pub path: PathBuf,
    /// The name of the framework, with its version.
    pub project: String,
    /// The first host of the site.
    pub host: String,
}

/// Why nothing was written.
#[derive(Debug)]
#[must_use]
pub enum NoWorkflow {
    /// The project cannot have a workflow as it is.
    Cannot(Cannot),
    /// The folder, its `azproxy.json` or the host does not fit; what azproxy says.
    Refused(Failure),
}

impl From<Failure> for NoWorkflow {
    fn from(failure: Failure) -> NoWorkflow {
        NoWorkflow::Refused(failure)
    }
}

impl From<Cannot> for NoWorkflow {
    fn from(cannot: Cannot) -> NoWorkflow {
        NoWorkflow::Cannot(cannot)
    }
}

impl NoWorkflow {
    /// The failure of the command.
    #[must_use]
    pub fn failure(self) -> Failure {
        match self {
            NoWorkflow::Cannot(cannot) => failure_of(&cannot),
            NoWorkflow::Refused(failure) => failure,
        }
    }
}

fn failure_of(cannot: &Cannot) -> Failure {
    let code = match cannot {
        Cannot::NoTool { .. } | Cannot::NoInstaller(_) => "workflow-no-tool",
        Cannot::NoCommand(_) | Cannot::NoList { .. } | Cannot::SeveralLocks(_) => "workflow-unknown",
        Cannot::NoRepository | Cannot::NoBranch | Cannot::BranchNotRead => "workflow-no-repository",
        Cannot::Name(_) => "workflow-name",
        Cannot::IsThere(_) => "workflow-there",
        Cannot::Disk { path, error } => return Failure::io(&path.display().to_string(), error),
    };
    refused(code, cannot.text())
}

/// `dir` from the top of the repository, in the folder `below`; `.` is that folder itself.
fn in_repository(below: &str, dir: &str) -> Result<String, Cannot> {
    walk::join(below, dir).ok_or_else(|| Cannot::Name(dir.to_string()))
}

/// A project that can have a workflow, before anything is written.
struct Ready {
    /// The top of the repository.
    top: PathBuf,
    tree: Tree,
    made_of: Project,
    host: String,
    /// The folder of the finished pages, from the folder of the project.
    place: String,
    build: Build,
}

/// The framework of a project that has an `azproxy.json` and can get a workflow with it, for a button; `None` when [`write`] would refuse it. It writes
/// nothing.
#[must_use]
pub fn offered(folder: &Path, limits: &SdtLimits) -> Option<Framework> {
    if !sitefile::present(folder) {
        return None;
    }
    let wanted = Wanted { verb: "workflow write", host: None, framework: None, output: None };
    // drop: a project without this button is as before, and `azproxy workflow write` says why it has none
    ready(folder, &wanted, limits, &mut std::io::sink()).ok().map(|ready| ready.build.framework)
}

/// Writes the workflow of the project in `folder`, and its `azproxy.json` when it has none. `err` says what that file could not take over.
///
/// # Errors
///
/// A refusal (2) for a folder that is not recognised, whose tool azci does not have, that is in no repository or has a workflow of this name already;
/// a usage failure (64) without a host for a project that has no `azproxy.json`; an IO failure (74).
pub fn write(folder: &Path, wanted: &Wanted<'_>, limits: &SdtLimits, rng: &mut dyn Rng, err: &mut dyn Write) -> Result<Written, NoWorkflow> {
    let ready = ready(folder, wanted, limits, err)?;
    if !sitefile::present(folder) {
        project::write_file(&ready.tree, &ready.made_of, &ready.host, &ready.place, rng, err)?;
    }
    let path = workflow::write(&ready.top, &ready.build, rng)?;
    Ok(Written { path, project: ready.made_of.text(), host: ready.host })
}

/// Reads the project, and refuses what cannot have a workflow: such a project gets no `azproxy.json` either.
fn ready(folder: &Path, wanted: &Wanted<'_>, limits: &SdtLimits, err: &mut dyn Write) -> Result<Ready, NoWorkflow> {
    let shown = folder.display().to_string();
    let repository = workflow::repository(folder)?;
    let there = repository.top.join(workflow::PATH);
    if fs::symlink_metadata(&there).is_ok() {
        return Err(Cannot::IsThere(there).into());
    }
    let tree = project::tree_of(folder, LOOK_WALK)?;
    let site = if sitefile::present(folder) {
        project::has_site_file(folder, wanted, limits, err)?;
        Some(site_of(folder, limits)?.meta)
    } else {
        None
    };
    let found: Recognised = match (&site, project::look_in(&tree)) {
        (Some(meta), _) if meta.site.kind == SiteKind::Wasix => {
            return Err(refused("workflow-not-static", format!("{shown} is a site that runs on the server, and the workflow is for pages that a tool makes")).into());
        }
        (Some(_), _) | (None, Look::HasSiteFile) => recognise(&tree),
        (None, Look::Php(name)) => return Err(refused("workflow-not-static", format!("{shown} is {name}, and the workflow is for pages that a tool makes")).into()),
        (None, Look::Web(found)) => found,
    };
    let made_of = project::chosen(&tree, &shown, found, wanted)?;
    let place = match &site {
        Some(meta) => walk::join("", &meta.package.root).ok_or_else(|| Cannot::Name(meta.package.root.clone()))?,
        None => project::place_of(&shown, &made_of, wanted)?,
    };
    let host = match &site {
        Some(meta) => match wanted.host {
            Some(host) if !meta.site.hosts.iter().any(|own| own == host) => {
                return Err(Failure::usage(format!("{}: the hosts of {shown} are in its azproxy.json, and {host} is none of them", wanted.verb)).into());
            }
            Some(host) => host.to_string(),
            None => meta.site.hosts.first().cloned().unwrap_or_default(),
        },
        None => project::new_host(&shown, &made_of, wanted)?.to_string(),
    };
    let project_folder = in_repository(&repository.below, &made_of.folder)?;
    let needs = installs::read(&repository.top, &project_folder, made_of.framework)?;
    if let ToolVersion::NotRead { file } = &needs.version {
        let _ = writeln!(err, "azproxy: what stands in {file} is no version: the workflow states none");
    }
    let build = Build {
        framework: made_of.framework,
        script: made_of.script,
        folder: project_folder,
        installs: needs.installs,
        install_in: needs.install_in,
        version: needs.version,
        output: in_repository(&repository.below, &place)?,
        branch: repository.branch,
    };
    workflow::text(&build)?;
    Ok(Ready { top: repository.top, tree, made_of, host, place, build })
}

/// `azproxy workflow write [FOLDER]`.
///
/// # Errors
///
/// A usage failure (64) for a word that is no verb, and what [`write`] says.
pub fn command(parsed: &Parsed, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let words: Vec<&str> = parsed.positionals.iter().map(String::as_str).collect();
    let folder = match words.as_slice() {
        ["write"] => ".",
        ["write", folder] => folder,
        _ => return Err(Failure::usage("workflow: the word is write: azproxy workflow write [FOLDER] --site HOST")),
    };
    let wanted = Wanted::of(parsed, "workflow write", parsed.value("site"))?;
    let written = write(Path::new(folder), &wanted, &Limits::default().sdt, &mut OsRng, err).map_err(NoWorkflow::failure)?;
    say(out, &format!("wrote {}: {}\nNext: commit it, then azci run ci:push --pages-to NETWORK/{}\n", written.path.display(), written.project, written.host))?;
    Ok(exit::OK)
}

#[cfg(test)]
#[path = "workflow_test.rs"]
mod tests;
