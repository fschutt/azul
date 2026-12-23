//! What brings the packages of a project, and the version of the program that builds it: read from the lock files, the lists and the version files
//! of the project and of the folders above it, up to the top of the repository. Nothing of the project is run.
//!
//! What the files do not say is said as such: a project without a version file has none, and two lock files side by side are a choice for a person.

use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

use azlin_sdt::{
    framework::Framework,
    workflow::{runs, Cannot, Installs, Runs, Tool, ToolVersion},
};
use serde_json::Value as Json;

use super::{
    frameworks::under,
    recognise::{upwards, PYTHON_LISTS},
};

/// The most bytes that are read of a file.
const MAX_BYTES: u64 = 4 * 1024 * 1024;
/// The most bytes that are read of the start of a lock file.
const MAX_START: u64 = 64 * 1024;
/// The longest version that is taken.
const MAX_VERSION: usize = 100;

/// What a project needs before its build.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Needs {
    pub installs: Installs,
    /// The folder of the lock file or the list, from the top of the repository.
    pub install_in: String,
    pub version: ToolVersion,
}

/// The files of a repository, read one at a time. A link is not followed: what it leads to is no file of the project.
struct Files<'a> {
    top: &'a Path,
}

impl Files<'_> {
    /// The path of a file; `None` when there is none.
    fn at(&self, dir: &str, name: &str) -> Option<PathBuf> {
        let path = self.top.join(under(dir, name));
        fs::symlink_metadata(&path).ok().filter(fs::Metadata::is_file)?;
        path.canonicalize().ok()?.starts_with(self.top.canonicalize().ok()?).then_some(path)
    }

    fn has(&self, dir: &str, name: &str) -> bool {
        self.at(dir, name).is_some()
    }

    /// The text; `None` for a file that is not there, is no text, or is larger than what is read.
    fn text(&self, dir: &str, name: &str) -> Option<String> {
        let mut text = String::new();
        fs::File::open(self.at(dir, name)?).ok()?.take(MAX_BYTES + 1).read_to_string(&mut text).ok()?;
        (text.len() as u64 <= MAX_BYTES).then_some(text)
    }

    /// The first lines of a file that may be large.
    fn start(&self, dir: &str, name: &str) -> Option<String> {
        let mut bytes = Vec::new();
        fs::File::open(self.at(dir, name)?).ok()?.take(MAX_START).read_to_end(&mut bytes).ok()?;
        Some(String::from_utf8_lossy(&bytes).into_owned())
    }

    fn json(&self, dir: &str, name: &str) -> Option<Json> {
        serde_json::from_str(&self.text(dir, name)?).ok()
    }
}

/// What the project in the folder `dir` needs; `top` is the top of its repository.
///
/// # Errors
///
/// A program that azci does not have, a project without a list of its packages, and several lock files side by side.
pub fn read(top: &Path, dir: &str, framework: Framework) -> Result<Needs, Cannot> {
    let files = Files { top };
    let tool = match runs(framework) {
        Runs::Nothing => return Ok(Needs { installs: Installs::Nothing, install_in: dir.to_string(), version: ToolVersion::NotStated }),
        Runs::NotThere(program) => return Err(Cannot::NoTool { framework, program }),
        Runs::With(tool) => tool,
    };
    let (installs, install_in) = match tool {
        Tool::Node => node(&files, dir, framework)?,
        Tool::Python => python(&files, dir, framework)?,
        Tool::Ruby => {
            let at = upwards(dir).into_iter().find(|at| files.has(at, "Gemfile")).ok_or(Cannot::NoList { framework, file: "Gemfile" })?;
            (Installs::Bundler, at.to_string())
        }
    };
    Ok(Needs { installs, install_in, version: version(&files, dir, tool) })
}

// ---------------------------------------------------------------------------------------------------------------------------------------
// The packages
// ---------------------------------------------------------------------------------------------------------------------------------------

/// The lock files of the programs that install npm packages.
static NODE_LOCKS: [(&str, Lock); 7] = [
    ("package-lock.json", Lock::Npm),
    ("npm-shrinkwrap.json", Lock::Npm),
    ("pnpm-lock.yaml", Lock::Pnpm),
    ("yarn.lock", Lock::Yarn),
    ("bun.lock", Lock::Bun),
    ("bun.lockb", Lock::Bun),
    ("deno.lock", Lock::Deno),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lock {
    Npm,
    Pnpm,
    Yarn,
    Bun,
    Deno,
}

impl Lock {
    /// The word of `packageManager` in `package.json`.
    fn word(self) -> &'static str {
        match self {
            Lock::Npm => "npm",
            Lock::Pnpm => "pnpm",
            Lock::Yarn => "yarn",
            Lock::Bun => "bun",
            Lock::Deno => "deno",
        }
    }
}

fn node(files: &Files<'_>, dir: &str, framework: Framework) -> Result<(Installs, String), Cannot> {
    if !files.has(dir, "package.json") {
        return Err(Cannot::NoList { framework, file: "package.json" });
    }
    for at in upwards(dir) {
        // A lock file further up belongs to the project only when that folder is the top of a workspace.
        if at != dir && !is_workspace(files, at) {
            continue;
        }
        let there: Vec<&(&str, Lock)> = NODE_LOCKS.iter().filter(|(name, _)| files.has(at, name)).collect();
        let Some(&&(_, first)) = there.first() else { continue };
        let lock = if there.iter().all(|(_, lock)| *lock == first) {
            first
        } else {
            let said = files.json(at, "package.json").and_then(|json| json.get("packageManager")?.as_str().map(str::to_string));
            let said = said.as_deref().map(|text| text.split_once('@').map_or(text, |(name, _)| name));
            there.iter().map(|(_, lock)| *lock).find(|lock| Some(lock.word()) == said).ok_or_else(|| Cannot::SeveralLocks(there.iter().map(|(name, _)| *name).collect()))?
        };
        let installs = match lock {
            Lock::Npm => Installs::NpmLocked,
            Lock::Pnpm => Installs::Pnpm,
            // The lock file of yarn 2 and later starts with a table of its own; the yarn of the store is 1.
            Lock::Yarn if files.start(at, "yarn.lock").is_some_and(|text| text.lines().any(|line| line == "__metadata:")) => return Err(Cannot::NoInstaller("yarn 2 or later")),
            Lock::Yarn => Installs::Yarn,
            Lock::Bun => return Err(Cannot::NoInstaller("bun")),
            Lock::Deno => return Err(Cannot::NoInstaller("deno")),
        };
        return Ok((installs, at.to_string()));
    }
    Ok((Installs::Npm, dir.to_string()))
}

/// Whether the packages of the folders below are installed from this one.
fn is_workspace(files: &Files<'_>, dir: &str) -> bool {
    files.has(dir, "pnpm-workspace.yaml") || files.json(dir, "package.json").is_some_and(|json| json.get("workspaces").is_some())
}

fn python(files: &Files<'_>, dir: &str, framework: Framework) -> Result<(Installs, String), Cannot> {
    for at in upwards(dir) {
        if let Some(list) = PYTHON_LISTS.iter().find(|list| files.has(at, list)) {
            return Ok((Installs::PipList((*list).to_string()), at.to_string()));
        }
        for (lock, program) in [("uv.lock", "uv"), ("poetry.lock", "poetry"), ("Pipfile.lock", "pipenv")] {
            if files.has(at, lock) {
                return Err(Cannot::NoInstaller(program));
            }
        }
    }
    let package = match framework {
        Framework::MkDocs => "mkdocs",
        // Its pages are Markdown, which it reads with this part only.
        Framework::Pelican => "\"pelican[markdown]\"",
        Framework::Sphinx => "sphinx",
        _ => return Err(Cannot::NoList { framework, file: "requirements.txt" }),
    };
    Ok((Installs::PipPackage(package), dir.to_string()))
}

// ---------------------------------------------------------------------------------------------------------------------------------------
// The version of the program
// ---------------------------------------------------------------------------------------------------------------------------------------

/// The version that the nearest file says: the one in the folder of the project before the ones above it.
fn version(files: &Files<'_>, dir: &str, tool: Tool) -> ToolVersion {
    let (own, listed): (&[&str], &str) = match tool {
        Tool::Node => (&[".nvmrc", ".node-version"], "nodejs"),
        Tool::Python => (&[".python-version"], "python"),
        Tool::Ruby => (&[".ruby-version"], "ruby"),
    };
    let in_folder = |at: &&str| {
        // a file of the version alone has one, or something is wrong with it
        let alone = own.iter().find(|name| files.has(at, name)).map(|name| {
            let first = files.text(at, name).and_then(|text| text.lines().map(|line| line.split_once('#').map_or(line, |(before, _)| before).trim().to_string()).find(|line| !line.is_empty()));
            stated(first.unwrap_or_default(), under(at, name))
        });
        let of_list = || {
            let text = files.text(at, ".tool-versions")?;
            let version = text.lines().find_map(|line| Some(line.strip_prefix(listed)?.strip_prefix([' ', '\t'])?.split_whitespace().next()?.to_string()))?;
            Some(stated(version, under(at, ".tool-versions")))
        };
        alone.or_else(of_list).or_else(|| in_the_packages(files, at, tool).map(|(version, name)| stated(version, under(at, name))))
    };
    upwards(dir).iter().find_map(in_folder).unwrap_or(ToolVersion::NotStated)
}

/// What a file says as the version of the program.
fn stated(text: String, file: String) -> ToolVersion {
    if is_version(&text) {
        ToolVersion::Stated(text)
    } else {
        ToolVersion::NotRead { file }
    }
}

/// The version that the list of the packages asks for, and the name of the list: `engines` of `package.json`, `ruby` of a `Gemfile`.
fn in_the_packages(files: &Files<'_>, at: &str, tool: Tool) -> Option<(String, &'static str)> {
    match tool {
        Tool::Node => files.json(at, "package.json")?.get("engines")?.get("node")?.as_str().map(|text| (text.trim().to_string(), "package.json")),
        Tool::Ruby => files.text(at, "Gemfile")?.lines().find_map(|line| {
            let rest = line.trim().strip_prefix("ruby ")?.trim_start();
            let quote = rest.chars().next().filter(|c| matches!(c, '"' | '\''))?;
            rest[1..].split_once(quote).map(|(version, _)| (version.to_string(), "Gemfile"))
        }),
        Tool::Python => None,
    }
}

/// Whether the text can be a version or a range of versions (`22`, `v22.9.1`, `lts/*`, `>=20 <25`, `ruby-3.4.1`).
fn is_version(text: &str) -> bool {
    !text.is_empty() && text.len() <= MAX_VERSION && text.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+' | '*' | '/' | '^' | '~' | '<' | '>' | '=' | '|' | ' ' | ','))
}

#[cfg(test)]
#[path = "installs_test.rs"]
mod tests;
