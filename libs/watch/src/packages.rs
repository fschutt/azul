//! Whether the package manager put a file there. It is asked only when a file has changed. Whoever is root can forge its answer, so a file that it
//! knows makes an alert lighter and never makes it go away.

use std::{path::Path, time::Duration};

use azlin_run_program::{End, Env, Output, Program, Run, Time, SYSTEM};

/// Who knows the files of the packages.
pub trait Packages: Send {
    /// The package that has this file, when the file is as the package brought it.
    fn package_of(&self, path: &Path) -> Option<String>;
}

/// No package manager that is known here.
#[derive(Clone, Copy, Debug)]
pub struct NoPackages;

impl Packages for NoPackages {
    fn package_of(&self, _: &Path) -> Option<String> {
        None
    }
}

/// `dpkg` of Debian and Ubuntu.
#[derive(Clone, Copy, Debug)]
pub struct Dpkg;

impl Packages for Dpkg {
    fn package_of(&self, path: &Path) -> Option<String> {
        let path = path.to_str()?;
        // the list of a package may still name the place from before /usr was merged
        let older = path.strip_prefix("/usr").filter(|rest| rest.starts_with("/lib/") || rest.starts_with("/bin/") || rest.starts_with("/sbin/"));
        let package = [Some(path), older].into_iter().flatten().find_map(|path| owner_in(&said("/usr/bin/dpkg-query", &["-S", path])?.1, path))?;
        let (_, changed) = said("/usr/bin/dpkg", &["--verify", &package])?;
        (!names(&changed, path) && !older.is_some_and(|older| names(&changed, older))).then_some(package)
    }
}

/// Parses `NAME[:ARCH]: PATH`. A file that several packages share, or that was diverted, counts as unowned.
fn owner_in(text: &str, path: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let (package, named) = line.split_once(": ")?;
        let is_name = !package.is_empty() && package.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"+-.:".contains(&byte));
        (named == path && is_name && !package.starts_with('-')).then(|| package.to_string())
    })
}

/// Whether a line of `dpkg --verify` (`??5??????   /usr/bin/x`) names the file.
fn names(text: &str, path: &str) -> bool {
    text.lines().any(|line| line.ends_with(path) && line[..line.len() - path.len()].ends_with(' '))
}

fn said(program: &str, words: &[&str]) -> Option<(bool, String)> {
    let limit = Time::AtMost(Duration::from_secs(120));
    let ran = Run::new(Program::file(program), words, Env::ours(&[SYSTEM]), limit).plain_words().err(Output::Dropped).run().ok()?;
    let End::Code(code) = ran.end else { return None };
    Some((code == 0, String::from_utf8_lossy(ran.out.whole().ok()?).into_owned()))
}

/// The package manager of this server.
#[must_use]
pub fn here() -> Box<dyn Packages> {
    if Path::new("/usr/bin/dpkg-query").is_file() {
        Box::new(Dpkg)
    } else {
        Box::new(NoPackages)
    }
}

#[cfg(test)]
#[path = "packages_test.rs"]
mod tests;
