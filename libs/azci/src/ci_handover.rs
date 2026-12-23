//! The pages of a workflow with the `azproxy.json` of the project. A build hands over its finished pages, and the file that says how they are served
//! lies in the repository, above the folder of the pages. azci takes it out of what it built, before the jobs start, and lays the pages at the
//! `package.root` of that file, in a folder of the run: azproxy deploys that folder.
//!
//! No job can bring or change this file: it is read from the commit (or from the checkout, when files are changed that no commit has). A repository
//! without one is deployed as the pages alone.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use serde_json::Value;

use crate::{
    azci_json::blob_at,
    ci_run::{slug, Entry},
    workflow::{Workflow, What},
};

/// The file of the site, as azproxy names it.
const NAME: &str = "azproxy.json";
/// The most bytes of it: what azproxy takes of one.
const LARGEST: u64 = 1 << 20;
/// The deepest folder whose parents are looked through.
const DEEPEST: usize = 32;

/// The folder that the artifact of the pages is made of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Uploaded {
    /// From the top of the repository, without a slash at either end; the top itself is empty.
    At(String),
    /// Several jobs make the artifact of different folders, or the name of the folder is known only when the job runs.
    NotKnown,
}

/// What the jobs of the run build.
#[derive(Clone, Copy, Debug)]
pub enum Built<'a> {
    Commit { root: &'a Path, sha: &'a str },
    /// A checkout as it lies there.
    Folder(&'a Path),
}

/// The file of the site that goes with the pages.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SiteFile {
    /// The repository has none for these pages.
    None,
    There { text: String, root: String },
}

/// Why the pages cannot go with the `azproxy.json` that is there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unfit {
    /// It cannot be read; the words of the disk or of git.
    Unreadable { file: String, why: String },
    /// It is no JSON, or its `package.root` is no folder.
    Broken { file: String, why: String },
    /// Its pages are another folder than the one of the workflow.
    OtherFolder { file: String, root: String, uploaded: String },
    /// The folder of the workflow is not known before the job runs.
    FolderNotKnown { file: String },
    /// The file lies in the checkout, and the commit does not have it.
    NotCommitted { file: String },
}

impl Unfit {
    pub fn text(&self) -> String {
        match self {
            Unfit::Unreadable { file, why } => format!("{file}: {why}"),
            Unfit::Broken { file, why } => format!("{file} cannot be used: {why}"),
            Unfit::OtherFolder { file, root, uploaded } => format!("the workflow hands over the folder {uploaded}, and {file} says package.root {root}: name the same folder in both"),
            Unfit::FolderNotKnown { file } => format!("the folder of actions/upload-pages-artifact is known only when the job runs, and {file} needs it: write its name into the workflow"),
            Unfit::NotCommitted { file } => format!("{file} is in no commit: commit it"),
        }
    }
}

/// The files of the sites of a run, by the id of the job that deploys.
pub type Files = BTreeMap<String, Result<SiteFile, Unfit>>;

/// A folder of the repository without `./` and slashes at its ends; `None` when it is no folder inside.
fn inside(path: &str) -> Option<String> {
    let path = path.trim();
    let path = ["${{ github.workspace }}", "${{github.workspace}}", "$GITHUB_WORKSPACE"].iter().find_map(|top| path.strip_prefix(top)).map_or(path, |rest| rest.trim_start_matches('/'));
    if path.starts_with(['/', '~']) || path.contains(['$', '*', '\n', '\\', '\0', ':']) {
        return None;
    }
    let parts: Vec<&str> = path.split('/').filter(|part| !part.is_empty() && *part != ".").collect();
    (parts.len() <= DEEPEST && !parts.contains(&"..")).then(|| parts.join("/"))
}

/// The folder that the jobs of the workflow make `artifact` of.
pub fn uploaded(workflow: &Workflow, artifact: &str) -> Uploaded {
    let mut found: Option<Option<String>> = None;
    for step in workflow.jobs.iter().flat_map(|job| &job.steps) {
        let What::Uses { action, with, .. } = &step.what else { continue };
        if action != "actions/upload-pages-artifact" {
            continue;
        }
        let (name, paths) = crate::ci_pages::upload_of(with);
        if name != artifact {
            continue;
        }
        let folder = match paths.as_slice() {
            [path] => inside(path),
            _ => None,
        };
        if found.as_ref().is_some_and(|before| *before != folder) {
            return Uploaded::NotKnown;
        }
        found = Some(folder);
    }
    found.flatten().map_or(Uploaded::NotKnown, Uploaded::At)
}

fn joined(dir: &str, name: &str) -> String {
    match (dir, name) {
        ("", name) => name.to_string(),
        (dir, "") => dir.to_string(),
        (dir, name) => format!("{dir}/{name}"),
    }
}

impl Built<'_> {
    /// The text of a file; `None` when what was built has none.
    fn text(self, file: &str) -> Result<Option<String>, Unfit> {
        let failed = |why: String| Unfit::Unreadable { file: file.to_string(), why };
        match self {
            Built::Commit { root, sha } => match blob_at(root, sha, file, LARGEST).map_err(failed)? {
                Some(text) => Ok(Some(text)),
                None if fs::symlink_metadata(root.join(file)).is_ok() => Err(Unfit::NotCommitted { file: file.to_string() }),
                None => Ok(None),
            },
            Built::Folder(root) => {
                let path = root.join(file);
                match fs::symlink_metadata(&path) {
                    Ok(meta) if meta.is_file() => {}
                    Ok(_) => return Err(failed("not a file".to_string())),
                    Err(e) if matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory) => return Ok(None),
                    Err(e) => return Err(failed(e.to_string())),
                }
                // a folder on the way may be a link that leads out of the checkout
                let real = |path: &Path| path.canonicalize().map_err(|e| failed(e.to_string()));
                if !real(&path)?.starts_with(real(root)?) {
                    return Err(failed("it lies outside of the checkout".to_string()));
                }
                crate::fsio::read_text_capped_as(&path, file, LARGEST).map(Some).map_err(failed)
            }
        }
    }
}

/// `package.root` of the file; without the key it is the folder of the file itself. azproxy checks all the rest.
fn root_of(file: &str, text: &str) -> Result<String, Unfit> {
    let broken = |why: String| Unfit::Broken { file: file.to_string(), why };
    let json: Value = serde_json::from_str(text).map_err(|e| broken(e.to_string()))?;
    match json.get("package").and_then(|package| package.get("root")) {
        None => Ok(String::new()),
        Some(Value::String(root)) => inside(root).ok_or_else(|| broken(format!("package.root {root:?} is no folder inside of the project"))),
        Some(_) => Err(broken("package.root is no text".to_string())),
    }
}

/// The nearest `azproxy.json` above the pages whose `package.root` is their folder.
pub fn find(built: Built<'_>, uploaded: &Uploaded) -> Result<SiteFile, Unfit> {
    let Uploaded::At(uploaded) = uploaded else {
        return match built.text(NAME)? {
            Some(_) => Err(Unfit::FolderNotKnown { file: NAME.to_string() }),
            None => Ok(SiteFile::None),
        };
    };
    let shown = |folder: &str| if folder.is_empty() { ".".to_string() } else { folder.to_string() };
    let above = |dir: &str| dir.rsplit_once('/').map_or(String::new(), |(above, _)| above.to_string());
    let mut other: Option<Unfit> = None;
    let mut dir = above(uploaded);
    loop {
        let file = joined(&dir, NAME);
        if let Some(text) = built.text(&file)? {
            let root = root_of(&file, &text)?;
            if joined(&dir, &root) == *uploaded {
                return Ok(SiteFile::There { text, root });
            }
            other.get_or_insert(Unfit::OtherFolder { file, root: shown(&root), uploaded: shown(uploaded) });
        }
        if dir.is_empty() {
            break;
        }
        dir = above(&dir);
    }
    let Some(other) = other else { return Ok(SiteFile::None) };
    // finished pages that are in the repository with their own file bring it along; one that only lies in the checkout is what a deploy by hand left
    match built.text(&joined(uploaded, NAME)) {
        Ok(Some(_)) if !uploaded.is_empty() => Ok(SiteFile::None),
        Ok(_) | Err(Unfit::NotCommitted { .. }) => Err(other),
        Err(why) => Err(why),
    }
}

/// The file of the site for each job of the run that deploys pages.
pub fn find_all(built: Built<'_>, entries: &[Entry]) -> Files {
    entries.iter().filter_map(|entry| Some((entry.id.clone(), find(built, &entry.pages.as_ref()?.uploaded)))).collect()
}

/// The folder for azproxy. `folder` holds the finished pages, `dir` is the folder of the run and `id` the job that deploys.
pub fn lay(dir: &Path, id: &str, folder: &Path, file: &SiteFile) -> Result<Laid, String> {
    let SiteFile::There { text, root } = file else { return Ok(Laid::AsMade(folder.to_path_buf())) };
    let pages = dir.join("pages");
    crate::private::make_folder(&pages).map_err(|e| crate::fsio::io_error(&pages, &e))?;
    let place = pages.join(slug(id));
    // a folder of this name would mix two builds
    fs::create_dir(&place).map_err(|e| crate::fsio::io_error(&place, &e))?;
    let laid = Laid::WithFile(place.clone());
    let to = place.join(root);
    fs::create_dir_all(&to).map_err(|e| crate::fsio::io_error(&to, &e))?;
    copy_pages(folder, &to)?;
    // the pages of a project that is its own output folder hold a file of this name: the one of the commit counts
    let target = place.join(NAME);
    if fs::symlink_metadata(&target).is_ok_and(|meta| !meta.is_dir()) {
        fs::remove_file(&target).map_err(|e| crate::fsio::io_error(&target, &e))?;
    }
    crate::fsio::write_whole(&target, text)?;
    Ok(laid)
}

/// Copies the pages. What cannot be read ends the deploy: a site with a page missing is worse than none.
fn copy_pages(from: &Path, to: &Path) -> Result<(), String> {
    let mut folders = vec![(from.to_path_buf(), to.to_path_buf())];
    while let Some((from, to)) = folders.pop() {
        for item in fs::read_dir(&from).map_err(|e| crate::fsio::io_error(&from, &e))? {
            let item = item.map_err(|e| crate::fsio::io_error(&from, &e))?;
            let (path, target) = (item.path(), to.join(item.file_name()));
            let failed = |e: std::io::Error| crate::fsio::io_error(&path, &e);
            let kind = item.file_type().map_err(failed)?;
            if kind.is_dir() {
                fs::create_dir(&target).map_err(failed)?;
                folders.push((path, target));
            } else if kind.is_file() {
                fs::copy(&path, &target).map_err(failed)?;
            } else {
                return Err(format!("{} is no file and no folder: azproxy serves files", path.display()));
            }
        }
    }
    Ok(())
}

/// The folder that azproxy deploys.
#[derive(Debug)]
pub enum Laid {
    /// The artifact itself.
    AsMade(PathBuf),
    /// A copy with the file of the site; it goes when the deploy is over.
    WithFile(PathBuf),
}

impl Laid {
    pub fn folder(&self) -> &Path {
        match self {
            Laid::AsMade(folder) | Laid::WithFile(folder) => folder,
        }
    }
}

impl Drop for Laid {
    fn drop(&mut self) {
        match self {
            Laid::AsMade(_) => {}
            // the artifact of the run keeps the pages: a copy that stays costs only its place
            Laid::WithFile(folder) => drop(fs::remove_dir_all(folder)),
        }
    }
}

#[cfg(test)]
#[path = "ci_handover_test.rs"]
mod tests;
