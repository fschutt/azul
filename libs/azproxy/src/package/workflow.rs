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
    limits::Limits as SdtLimits,
    sitefile,
    sitemeta::Kind as SiteKind,
    workflow::{self, Build, Cannot},
};
use azul_crypto::{rng::OsRng, Rng};

use super::{
    installs,
    project::{self, refused, Look, Wanted},
    recognise::{recognise, Recognised},
    walk::{self, LOOK_WALK},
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

/// The failure for a project that gets no workflow.
fn failure_of(cannot: &Cannot) -> Failure {
    let code = match cannot {
        Cannot::NoTool { .. } | Cannot::NoInstaller(_) => "workflow-no-tool",
        Cannot::NoCommand(_) | Cannot::NoList { .. } | Cannot::SeveralLocks(_) => "workflow-unknown",
        Cannot::NoRepository | Cannot::NoBranch => "workflow-no-repository",
        Cannot::Name(_) => "workflow-name",
        Cannot::IsThere(_) => "workflow-there",
        Cannot::Disk { path, error } => return Failure::io(&path.display().to_string(), error),
    };
    refused(code, cannot.text())
}

/// `dir` from the top of the repository, in the folder `below`; `.` is that folder itself.
fn in_repository(below: &str, dir: &str) -> Result<String, Failure> {
    walk::join(below, dir).ok_or_else(|| failure_of(&Cannot::Name(dir.to_string())))
}

/// Writes the workflow of the project in `folder`, and its `azproxy.json` when it has none. `err` says what that file could not take over.
///
/// # Errors
///
/// A refusal (2) for a folder that is not recognised, whose tool azci does not have, that is in no repository or has a workflow of this name already;
/// a usage failure (64) without a host for a project that has no `azproxy.json`; an IO failure (74).
pub fn write(folder: &Path, wanted: &Wanted<'_>, limits: &SdtLimits, rng: &mut dyn Rng, err: &mut dyn Write) -> Result<Written, Failure> {
    let shown = folder.display().to_string();
    let repository = workflow::repository(folder).map_err(|cannot| failure_of(&cannot))?;
    let there = repository.top.join(workflow::PATH);
    if fs::symlink_metadata(&there).is_ok() {
        return Err(failure_of(&Cannot::IsThere(there)));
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
            return Err(refused("workflow-not-static", format!("{shown} is a site that runs on the server, and the workflow is for pages that a tool makes")));
        }
        (Some(_), _) | (None, Look::HasSiteFile) => recognise(&tree),
        (None, Look::Php(name)) => return Err(refused("workflow-not-static", format!("{shown} is {name}, and the workflow is for pages that a tool makes"))),
        (None, Look::Web(found)) => found,
    };
    let made_of = project::chosen(&tree, &shown, found, wanted)?;
    let place = match &site {
        Some(meta) => walk::join("", &meta.package.root).ok_or_else(|| failure_of(&Cannot::Name(meta.package.root.clone())))?,
        None => project::place_of(&shown, &made_of, wanted)?,
    };
    let host = match &site {
        Some(meta) => match wanted.host {
            Some(host) if !meta.site.hosts.iter().any(|own| own == host) => {
                return Err(Failure::usage(format!("{}: the hosts of {shown} are in its azproxy.json, and {host} is none of them", wanted.verb)));
            }
            Some(host) => host.to_string(),
            None => meta.site.hosts.first().cloned().unwrap_or_default(),
        },
        None => project::new_host(&shown, &made_of, wanted)?.to_string(),
    };
    let project_folder = in_repository(&repository.below, &made_of.folder)?;
    let needs = installs::read(&repository.top, &project_folder, made_of.framework).map_err(|cannot| failure_of(&cannot))?;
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
    // What has no workflow gets no azproxy.json either.
    workflow::text(&build).map_err(|cannot| failure_of(&cannot))?;
    if site.is_none() {
        project::write_file(&tree, &made_of, &host, &place, rng, err)?;
    }
    let path = workflow::write(&repository.top, &build).map_err(|cannot| failure_of(&cannot))?;
    Ok(Written { path, project: made_of.text(), host })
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
    let written = write(Path::new(folder), &wanted, &Limits::default().sdt, &mut OsRng, err)?;
    say(out, &format!("wrote {}: {}\nNext: commit it, then azci run ci:push --pages-to NETWORK/{}\n", written.path.display(), written.project, written.host))?;
    Ok(exit::OK)
}

#[cfg(test)]
#[path = "workflow_test.rs"]
mod tests;
