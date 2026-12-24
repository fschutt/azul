//! The workflow that builds a project and hands its finished pages over: `.github/workflows/pages.yml`, written once. `azproxy workflow` and the
//! window of AzWorkspace call [`write`]; neither has text of its own.
//!
//! What builds is this file, and azci runs it. How the pages are served stands in `azproxy.json` alone: no command is ever in that file, and no
//! framework is named in this one. azci takes the `azproxy.json` of the commit it built and gives it to azproxy with the pages.

use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

use azul_crypto::rng::Rng;

use crate::{
    framework::{BuildScript, Framework},
    partfile::PartFile,
};

/// Where the workflow lies, from the top of the repository.
pub static PATH: &str = ".github/workflows/pages.yml";
/// The most bytes of `.git` and `HEAD` that are read.
const MAX_HEAD_BYTES: u64 = 4096;
/// The longest name or folder that goes into the file.
const MAX_WORD_CHARS: usize = 500;

/// The program that runs the build, with the action that brings it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Node,
    Python,
    Ruby,
}

impl Tool {
    /// The action, and its input for the version.
    fn action(self) -> (&'static str, &'static str) {
        match self {
            Tool::Node => ("actions/setup-node@v4", "node-version"),
            Tool::Python => ("actions/setup-python@v5", "python-version"),
            Tool::Ruby => ("ruby/setup-ruby@v1", "ruby-version"),
        }
    }
}

/// What brings the packages of the project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Installs {
    /// The pages lie there finished.
    Nothing,
    /// `package-lock.json` is there.
    NpmLocked,
    /// A `package.json` without a lock file.
    Npm,
    Yarn,
    Pnpm,
    /// The file with the list, from the folder of the install.
    PipList(String),
    /// No list: the package of the tool itself.
    PipPackage(&'static str),
    Bundler,
}

impl Installs {
    /// The program of the build. `None`: no program is needed.
    #[must_use]
    pub fn tool(&self) -> Option<Tool> {
        match self {
            Installs::Nothing => None,
            Installs::NpmLocked | Installs::Npm | Installs::Yarn | Installs::Pnpm => Some(Tool::Node),
            Installs::PipList(_) | Installs::PipPackage(_) => Some(Tool::Python),
            Installs::Bundler => Some(Tool::Ruby),
        }
    }

    /// The command. `None`: nothing is installed.
    #[must_use]
    pub fn line(&self) -> Option<String> {
        match self {
            Installs::Nothing => None,
            Installs::NpmLocked => Some("npm ci".to_string()),
            Installs::Npm => Some("npm install".to_string()),
            Installs::Yarn => Some("yarn install --frozen-lockfile".to_string()),
            Installs::Pnpm => Some("pnpm install --frozen-lockfile".to_string()),
            Installs::PipList(file) => Some(format!("pip install -r {file}")),
            Installs::PipPackage(name) => Some(format!("pip install {name}")),
            Installs::Bundler => Some("bundle install".to_string()),
        }
    }
}

/// The version of the tool, as the project says it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToolVersion {
    Stated(String),
    /// No file of the project says one.
    NotStated,
    /// This file is there for it, and what stands in it is no version. The workflow states none.
    NotRead { file: String },
}

/// A project that is to be built. The folders are from the top of the repository, without a slash at either end; the top itself is empty.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Build {
    pub framework: Framework,
    pub script: BuildScript,
    /// The folder of the project.
    pub folder: String,
    pub installs: Installs,
    /// Where the lock file or the list lies: the project, or a folder above it.
    pub install_in: String,
    pub version: ToolVersion,
    /// The folder of the finished pages.
    pub output: String,
    /// The branch whose commits are built.
    pub branch: String,
}

/// Why there is no workflow.
#[derive(Debug)]
#[must_use]
pub enum Cannot {
    /// The tool store of azci has no such program yet.
    NoTool { framework: Framework, program: &'static str },
    /// The project brings its packages with a program that azci does not have.
    NoInstaller(&'static str),
    /// Nothing in the project says which packages build it: this file is missing.
    NoList { framework: Framework, file: &'static str },
    /// Lock files of several programs lie side by side.
    SeveralLocks(Vec<&'static str>),
    /// Only the project knows its command.
    NoCommand(Framework),
    /// The folder is in no git repository, and azci builds commits.
    NoRepository,
    /// The repository is at a commit and on no branch.
    NoBranch,
    /// git keeps the branches in another form than a file for each (`reftable`).
    BranchNotRead,
    /// A name that a workflow would read as something else.
    Name(String),
    /// A workflow of this name is there; it stays as it is.
    IsThere(PathBuf),
    Disk { path: PathBuf, error: io::Error },
}

impl Cannot {
    /// The words of azproxy.
    #[must_use]
    pub fn text(&self) -> String {
        match self {
            Cannot::NoTool { framework, program } => format!("{} is built by {program}, and azci has no {program} yet", framework.name()),
            Cannot::NoInstaller(program) => format!("the project installs its packages with {program}, and azci has no {program} yet"),
            Cannot::NoList { framework, file } => format!("the project has no {file}, and nothing else says which {} builds it", framework.name()),
            Cannot::SeveralLocks(files) => format!("the project has more than one lock file ({}): keep the one that is used", files.join(", ")),
            Cannot::NoCommand(framework) => format!("{} has no build command that holds for every project: write {PATH} by hand", framework.name()),
            Cannot::NoRepository => "the folder is in no git repository, and azci builds what is committed".to_string(),
            Cannot::NoBranch => "the repository is on no branch: change to the branch that is to be built (git switch NAME)".to_string(),
            Cannot::BranchNotRead => "git keeps the branches of this repository in a form that is not read here (reftable): write the workflow by hand".to_string(),
            Cannot::Name(name) => format!("{name:?} cannot stand in a workflow: give the folder or the branch another name"),
            Cannot::IsThere(path) => format!("{} is there already and stays as it is", path.display()),
            Cannot::Disk { path, error } => format!("{}: {error}", path.display()),
        }
    }
}

/// What a framework needs to be built.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Runs {
    /// The pages lie there finished.
    Nothing,
    With(Tool),
    /// A program that the tool store of azci does not have yet.
    NotThere(&'static str),
}

/// What `framework` is built with.
#[must_use]
pub fn runs(framework: Framework) -> Runs {
    match framework {
        Framework::StaticHtml => Runs::Nothing,
        Framework::Hugo => Runs::NotThere("hugo"),
        Framework::Zola => Runs::NotThere("zola"),
        Framework::Blazor => Runs::NotThere("dotnet"),
        Framework::Jekyll => Runs::With(Tool::Ruby),
        Framework::MkDocs | Framework::Pelican | Framework::Sphinx => Runs::With(Tool::Python),
        Framework::Analog
        | Framework::Angular
        | Framework::Astro
        | Framework::Docusaurus
        | Framework::Eleventy
        | Framework::Ember
        | Framework::Gatsby
        | Framework::Hexo
        | Framework::Hono
        | Framework::NextJs
        | Framework::Nuxt
        | Framework::Preact
        | Framework::Qwik
        | Framework::React
        | Framework::Remix
        | Framework::SolidStart
        | Framework::SvelteKit
        | Framework::VitePress
        | Framework::Vue => Runs::With(Tool::Node),
    }
}

/// The variable that keeps the tool from sending numbers about the build: no job may reach that host.
fn quiet(framework: Framework) -> Option<(&'static str, &'static str)> {
    match framework {
        Framework::Angular => Some(("NG_CLI_ANALYTICS", "false")),
        Framework::Astro => Some(("ASTRO_TELEMETRY_DISABLED", "1")),
        Framework::Gatsby => Some(("GATSBY_TELEMETRY_DISABLED", "1")),
        Framework::NextJs => Some(("NEXT_TELEMETRY_DISABLED", "1")),
        Framework::Nuxt => Some(("NUXT_TELEMETRY_DISABLED", "1")),
        Framework::Analog
        | Framework::Blazor
        | Framework::Docusaurus
        | Framework::Eleventy
        | Framework::Ember
        | Framework::Hexo
        | Framework::Hono
        | Framework::Hugo
        | Framework::Jekyll
        | Framework::MkDocs
        | Framework::Pelican
        | Framework::Preact
        | Framework::Qwik
        | Framework::React
        | Framework::Remix
        | Framework::SolidStart
        | Framework::Sphinx
        | Framework::StaticHtml
        | Framework::SvelteKit
        | Framework::VitePress
        | Framework::Vue
        | Framework::Zola => None,
    }
}

/// `text` as a value of the file. A sign that YAML or the expressions of a workflow would read is refused, not escaped.
fn value(text: &str) -> Result<String, Cannot> {
    let plain = |c: char| !c.is_control() && !matches!(c, '"' | '\\' | '$' | '\u{85}' | '\u{2028}' | '\u{2029}' | '\u{feff}');
    if text.is_empty() || text.chars().count() > MAX_WORD_CHARS || !text.chars().all(plain) {
        return Err(Cannot::Name(text.to_string()));
    }
    Ok(format!("\"{text}\""))
}

/// The command that makes the pages, with the output folder where the command itself names it.
fn command(build: &Build) -> Result<Option<String>, Cannot> {
    if build.framework == Framework::StaticHtml {
        return Ok(None);
    }
    let line = build.framework.build_line(build.script).ok_or(Cannot::NoCommand(build.framework))?;
    if build.framework != Framework::Sphinx {
        return Ok(Some(line));
    }
    // The last word of `sphinx-build` is the place, from the folder of conf.py.
    let place = build.framework.row().outputs.iter().find(|place| joined(&build.folder, place).as_deref() == Some(build.output.as_str()));
    let place = place.ok_or_else(|| Cannot::Name(build.output.clone()))?;
    let (start, _) = line.rsplit_once(' ').ok_or(Cannot::NoCommand(build.framework))?;
    Ok(Some(format!("{start} {place}")))
}

/// `place` from the folder `dir`, with `..` taken out; `None` when it leads out of the repository.
fn joined(dir: &str, place: &str) -> Option<String> {
    let mut parts: Vec<&str> = dir.split('/').filter(|part| !part.is_empty()).collect();
    for part in place.split('/').filter(|part| !part.is_empty() && *part != ".") {
        if part == ".." {
            parts.pop()?;
        } else {
            parts.push(part);
        }
    }
    Some(parts.join("/"))
}

/// The text of the workflow.
///
/// # Errors
///
/// A framework whose program azci does not have, one without a command, and a name that cannot stand in the file.
pub fn text(build: &Build) -> Result<String, Cannot> {
    match runs(build.framework) {
        Runs::NotThere(program) => return Err(Cannot::NoTool { framework: build.framework, program }),
        Runs::Nothing | Runs::With(_) => {}
    }
    // The branches of a workflow are patterns.
    if build.branch.contains(['*', '?', '+', '[', ']', '!']) {
        return Err(Cannot::Name(build.branch.clone()));
    }
    let mut out = format!("name: Pages\n\non:\n  push:\n    branches: [{}]\n\npermissions:\n  contents: read\n  pages: write\n  id-token: write\n\njobs:\n  pages:\n    runs-on: ubuntu-latest\n", value(&build.branch)?);
    if let Some((name, set)) = quiet(build.framework) {
        out.push_str(&format!("    env:\n      {name}: \"{set}\"\n"));
    }
    // The whole history: some tools write the day of the last change under a page.
    out.push_str("    steps:\n      - uses: actions/checkout@v4\n        with:\n          fetch-depth: 0\n");
    if let Some(tool) = build.installs.tool() {
        let (action, input) = tool.action();
        out.push_str(&format!("      - uses: {action}\n"));
        match &build.version {
            ToolVersion::Stated(version) => out.push_str(&format!("        with:\n          {input}: {}\n", value(version)?)),
            ToolVersion::NotStated | ToolVersion::NotRead { .. } => {}
        }
    }
    for (line, folder) in [(build.installs.line(), &build.install_in), (command(build)?, &build.folder)] {
        let Some(line) = line else { continue };
        out.push_str(&format!("      - run: {line}\n"));
        if !folder.is_empty() {
            out.push_str(&format!("        working-directory: {}\n", value(folder)?));
        }
    }
    let output = if build.output.is_empty() { "." } else { &build.output };
    // azci takes the folder from this line, and these signs make a pattern or another place of it
    if output.contains(['*', ':']) || output.starts_with('~') {
        return Err(Cannot::Name(output.to_string()));
    }
    out.push_str(&format!("      - uses: actions/upload-pages-artifact@v3\n        with:\n          path: {}\n      - uses: actions/deploy-pages@v4\n", value(output)?));
    Ok(out)
}

/// The repository that a folder lies in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Repository {
    /// Its top.
    pub top: PathBuf,
    /// The folder from there; empty for the top itself.
    pub below: String,
    pub branch: String,
}

/// Finds the repository of `folder` and the branch it is on, from the files of git.
///
/// # Errors
///
/// No repository, no branch, a name that is no text, and the error of the disk.
pub fn repository(folder: &Path) -> Result<Repository, Cannot> {
    let disk = |path: &Path| {
        let path = path.to_path_buf();
        move |error: io::Error| Cannot::Disk { path, error }
    };
    let folder = folder.canonicalize().map_err(disk(folder))?;
    let top = folder.ancestors().find(|dir| fs::symlink_metadata(dir.join(".git")).is_ok()).ok_or(Cannot::NoRepository)?.to_path_buf();
    let below = folder.strip_prefix(&top).ok().and_then(Path::to_str).map(|path| path.replace('\\', "/")).ok_or_else(|| Cannot::Name(folder.display().to_string()))?;
    let git = top.join(".git");
    // A second checkout of a repository has a file there, which names the folder.
    let git = if git.is_file() {
        let text = small(&git).map_err(disk(&git))?;
        let named = text.strip_prefix("gitdir:").map(str::trim).filter(|path| !path.is_empty()).ok_or(Cannot::NoRepository)?;
        top.join(named)
    } else {
        git
    };
    let head = git.join("HEAD");
    let text = small(&head).map_err(disk(&head))?;
    let branch = text.trim().strip_prefix("ref: refs/heads/").ok_or(Cannot::NoBranch)?.to_string();
    // what git writes there when the branches are in a table
    if branch == ".invalid" {
        return Err(Cannot::BranchNotRead);
    }
    Ok(Repository { top, below, branch })
}

fn small(path: &Path) -> io::Result<String> {
    use io::Read;
    let mut text = String::new();
    fs::File::open(path)?.take(MAX_HEAD_BYTES).read_to_string(&mut text)?;
    Ok(text)
}

/// Writes the workflow into the repository `top` and says where it lies. One that is there is never written over, and one that could not be written
/// whole is not there.
///
/// # Errors
///
/// What [`text`] says, a workflow that is there already, a link on the way to it, and the error of the disk.
pub fn write(top: &Path, build: &Build, rng: &mut dyn Rng) -> Result<PathBuf, Cannot> {
    let text = text(build)?;
    let path = top.join(PATH);
    let is_there = || fs::symlink_metadata(&path).is_ok();
    if is_there() {
        return Err(Cannot::IsThere(path));
    }
    let mut folder = top.to_path_buf();
    for name in Path::new(PATH).parent().into_iter().flat_map(Path::iter) {
        folder.push(name);
        match fs::symlink_metadata(&folder) {
            Ok(meta) if meta.is_dir() => {}
            // whoever made the project would choose the place
            Ok(_) => return Err(Cannot::Disk { path: folder, error: io::Error::other("it is a link or a file, and the workflow needs a folder there") }),
            Err(error) if error.kind() == io::ErrorKind::NotFound => fs::create_dir(&folder).map_err(|error| Cannot::Disk { path: folder.clone(), error })?,
            Err(error) => return Err(Cannot::Disk { path: folder, error }),
        }
    }
    let mut part = PartFile::create(&path, rng).map_err(|error| Cannot::Disk { path: path.clone(), error: io::Error::other(error.to_string()) })?;
    part.write_all(text.as_bytes()).map_err(|error| Cannot::Disk { path: path.clone(), error })?;
    match part.commit_new() {
        Ok(()) => Ok(path),
        // somebody was faster
        Err(_) if is_there() => Err(Cannot::IsThere(path)),
        Err(error) => Err(Cannot::Disk { path: path.clone(), error: io::Error::other(error.to_string()) }),
    }
}

#[cfg(test)]
#[path = "workflow_test.rs"]
mod tests;
