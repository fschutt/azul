//! The pages of a workflow with the `azproxy.json` of the project. A build hands over its finished pages, and the file that says how they are served
//! lies in the repository, above the folder of the pages. azci takes it out of what it built, before the jobs start, and lays the pages at the
//! `package.root` of that file, in a folder of the run: azproxy deploys that folder.
//!
//! No job can bring or change this file: it is read from the commit (or from the checkout, when files are changed that no commit has). A repository
//! without one is deployed as the pages alone, and pages that hold one which a job made are not deployed.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use serde_json::Value;

use crate::{
    azci_json::blob_at,
    ci_run::{slug, Entry},
    expr::Tri,
    git::{Repository, Trouble},
    git_checkout::Which,
    workflow::{Workflow, What},
};

/// The file of the site, as azproxy names it.
const NAME: &str = "azproxy.json";
/// The most bytes of it: what azproxy takes of one.
const LARGEST: u64 = 1 << 20;
/// The other name of it, which azproxy takes as well.
const OLD_NAME: &str = "sdt.toml";
/// The most files of the name that a sentence lists, and the most characters of them.
const MOST_NAMED: usize = 3;
const MOST_LISTED: usize = 300;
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
    None { beside: Beside },
    There { text: String, root: String },
}

/// The files of this name in a repository that has none for the pages.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Beside {
    Nothing,
    /// They are for other folders.
    Files(Vec<String>),
    /// git does not list the files, and only the folders above the pages were looked at.
    NotLooked { why: String },
}

/// The first of the files, for a sentence.
fn listed(files: &[String]) -> String {
    let named = crate::textfmt::cut(&files.iter().take(MOST_NAMED).map(String::as_str).collect::<Vec<_>>().join(", "), MOST_LISTED);
    if files.len() > MOST_NAMED { format!("{named} and {} more", files.len() - MOST_NAMED) } else { named }
}

impl SiteFile {
    /// What the person has to know of a site that goes out without the rules of a file.
    pub fn note(&self) -> Option<String> {
        match self {
            SiteFile::There { .. } | SiteFile::None { beside: Beside::Nothing } => None,
            SiteFile::None { beside: Beside::Files(files) } => Some(format!("not used, because no package.root there is the folder that the workflow hands over: {}", listed(files))),
            SiteFile::None { beside: Beside::NotLooked { why } } => Some(format!("whether the project has an {NAME} for these pages is not known: {why}")),
        }
    }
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
    // what does not run hands nothing over
    for step in workflow.jobs.iter().filter(|job| job.condition != Tri::False).flat_map(|job| &job.steps).filter(|step| step.condition != Tri::False) {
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
            Built::Folder(root) => crate::fsio::read_inside(root, file, LARGEST).map_err(failed),
        }
    }

    /// Every file of the name, wherever it lies.
    fn beside(self) -> Beside {
        let is_one = |path: &str| path.rsplit('/').next() == Some(NAME);
        let names = || -> Result<Vec<String>, Trouble> {
            Ok(match self {
                Built::Commit { root, sha } => {
                    let repository = Repository::at(root)?;
                    let files = repository.reader()?.files_of(repository.commit(sha)?)?;
                    files.into_keys().map(|path| path.to_string()).filter(|path| is_one(path)).collect()
                }
                Built::Folder(root) => Repository::at(root)?.files(Which::Both)?.into_iter().filter(|path| is_one(path)).collect(),
            })
        };
        match names() {
            Err(why) => Beside::NotLooked { why: why.into() },
            Ok(files) if files.is_empty() => Beside::Nothing,
            Ok(files) => Beside::Files(files),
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

/// The nearest `azproxy.json` above the pages whose `package.root` is their folder, else the one that the commit has in the folder itself.
pub fn find(built: Built<'_>, uploaded: &Uploaded) -> Result<SiteFile, Unfit> {
    let uploaded = match uploaded {
        Uploaded::At(uploaded) => uploaded,
        Uploaded::NotKnown => {
            if built.text(NAME)?.is_some() {
                return Err(Unfit::FolderNotKnown { file: NAME.to_string() });
            }
            return match built.beside() {
                Beside::Nothing => Ok(SiteFile::None { beside: Beside::Nothing }),
                Beside::Files(files) => Err(Unfit::FolderNotKnown { file: listed(&files) }),
                Beside::NotLooked { why } => Err(Unfit::Unreadable { file: NAME.to_string(), why }),
            };
        }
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
    // finished pages that are in the repository with their own file bring it along, as the commit has it
    match (built.text(&joined(uploaded, NAME)), other) {
        (Ok(Some(text)), _) => Ok(SiteFile::There { text, root: String::new() }),
        // one that only lies in the checkout is what a deploy by hand left
        (Ok(None) | Err(Unfit::NotCommitted { .. }), Some(other)) => Err(other),
        (Ok(None) | Err(Unfit::NotCommitted { .. }), None) => Ok(SiteFile::None { beside: built.beside() }),
        (Err(why), _) => Err(why),
    }
}

/// The file of the site for each job of the run that deploys pages.
pub fn find_all(built: Built<'_>, entries: &[Entry]) -> Files {
    entries.iter().filter_map(|entry| Some((entry.id.clone(), find(built, &entry.pages.as_ref()?.uploaded)))).collect()
}

/// The name under which azproxy would find a file of the site in the copy. It asks the disk as azproxy does: one that does not tell large and small
/// letters apart finds the file under other spellings too, `azproxy.j\u{17f}on` among them.
fn found_in(place: &Path) -> Result<Option<&'static str>, String> {
    for name in [NAME, OLD_NAME] {
        let path = place.join(name);
        match fs::symlink_metadata(&path) {
            Ok(_) => return Ok(Some(name)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(crate::fsio::io_error(&path, &e)),
        }
    }
    Ok(None)
}

/// The folder for azproxy, a copy: azproxy writes into it, and the artifact stays as the job made it. `folder` holds the finished pages, `dir` is the
/// folder of the run and `id` the job that deploys.
pub fn lay(dir: &Path, id: &str, folder: &Path, file: &SiteFile) -> Result<Laid, String> {
    let root = match file {
        SiteFile::There { root, .. } => root.as_str(),
        SiteFile::None { .. } => "",
    };
    let pages = dir.join("pages");
    crate::private::make_folder(&pages).map_err(|e| crate::fsio::io_error(&pages, &e))?;
    let place = pages.join(slug(id));
    // a folder of this name would mix two builds
    fs::create_dir(&place).map_err(|e| crate::fsio::io_error(&place, &e))?;
    let laid = Laid(place.clone());
    let to = place.join(root);
    fs::create_dir_all(&to).map_err(|e| crate::fsio::io_error(&to, &e))?;
    copy_pages(folder, &to)?;
    let SiteFile::There { text, .. } = file else {
        return match found_in(&place)? {
            Some(name) => Err(format!("a job made the {name} of the pages, and it would say how they are served: commit the {NAME} of the project")),
            None => Ok(laid),
        };
    };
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

/// The folder that azproxy deploys; it goes when the deploy is over.
#[derive(Debug)]
pub struct Laid(PathBuf);

impl Laid {
    pub fn folder(&self) -> &Path {
        &self.0
    }
}

impl Drop for Laid {
    fn drop(&mut self) {
        // the artifact of the run keeps the pages: a copy that stays costs only its place
        drop(fs::remove_dir_all(&self.0));
    }
}

#[cfg(test)]
#[path = "ci_handover_test.rs"]
mod tests;
