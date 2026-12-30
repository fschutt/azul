//! The builds of a site that this computer made: one line for each file that `azproxy package` or AzDrive's "Package as page" wrote
//! for a host, so that the next package of the host has a higher number and `azproxy deploy --percent` and `azproxy site preview` can name a
//! version by its number and say its root, the hash that names the file, in the record.
//!
//! ```text
//! <folder of azproxy>/builds/HOST.txt
//! azproxy-builds 1
//! build <version> <root, 64 hexadecimal digits> <seconds since 1970>
//! ```
//!
//! The newest line of a version is the one that counts: a build with the same number and other content replaces it. The list holds the
//! last [`MAX_BUILDS`] builds of the site. The list and the ledger that reads it are shared: the azproxy program and AzDrive keep one list
//! in one folder, so a page that AzDrive packages is the version after the one that the command line packaged.

use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

use azul_crypto::rng::OsRng;

use crate::{
    error::{Result, SdtError},
    filelock,
    pack::Ledger,
    proxy,
    sitemeta::SiteMeta,
    text::{hex, unhex},
};

/// The first line of the file.
pub const BUILDS_HEADER: &str = "azproxy-builds 1";
/// The most builds the list of a site keeps.
pub const MAX_BUILDS: usize = 200;
/// The most bytes of a list that are read.
pub const MAX_LIST_BYTES: u64 = 64 * 1024;

/// One build.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Build {
    pub version: u64,
    pub root: [u8; 32],
    /// Seconds since 1970 when it was made.
    pub time: u64,
}

/// The file of the list of `host` in the folder of azproxy `home`.
///
/// # Errors
///
/// `sdt-site-name` for a host that is no host name (it would name a path outside the folder of the lists).
pub fn file(home: &Path, host: &str) -> Result<PathBuf> {
    if !proxy::valid_host(host) {
        return Err(SdtError::input("sdt-site-name", format!("{host:?} is not a host name: lower case letters, digits, - and . (for example pages.example.org)")));
    }
    Ok(home.join("builds").join(format!("{host}.txt")))
}

/// The builds of the site `host`, oldest first. A site with no list has no build.
///
/// # Errors
///
/// `sdt-builds-file` for a file that is not a list of builds (the sentence names the file and the line), `sdt-io` for a file that cannot be
/// read, `sdt-site-name` for a host that is none.
pub fn read(home: &Path, host: &str) -> Result<Vec<Build>> {
    let path = file(home, host)?;
    if !path.is_file() {
        return Ok(Vec::new());
    }
    let mut bytes = Vec::new();
    fs::File::open(&path).and_then(|file| file.take(MAX_LIST_BYTES + 1).read_to_end(&mut bytes)).map_err(|error| SdtError::io(format!("{}: {error}", path.display())))?;
    let bad = |number: usize, why: &str| SdtError::input("sdt-builds-file", format!("{} line {number}: {why}", path.display()));
    if bytes.len() as u64 > MAX_LIST_BYTES {
        return Err(bad(1, &format!("the list is over {MAX_LIST_BYTES} bytes")));
    }
    let text = String::from_utf8(bytes).map_err(|_| bad(1, "the list is not text"))?;
    let mut lines = text.lines().enumerate().map(|(at, line)| (at + 1, line));
    if lines.next().map(|(_, line)| line) != Some(BUILDS_HEADER) {
        return Err(bad(1, &format!("the first line is {BUILDS_HEADER:?}")));
    }
    let mut builds = Vec::new();
    for (number, line) in lines {
        let parts: Vec<&str> = line.split(' ').collect();
        let [word, version, root, time] = parts.as_slice() else { return Err(bad(number, "a line is \"build VERSION ROOT TIME\"")) };
        if *word != "build" {
            return Err(bad(number, "a line is \"build VERSION ROOT TIME\""));
        }
        builds.push(Build {
            version: version.parse().map_err(|_| bad(number, "the version is no number"))?,
            root: unhex::<32>(root).ok_or_else(|| bad(number, "the root is no hash"))?,
            time: time.parse().map_err(|_| bad(number, "the time is no number"))?,
        });
    }
    Ok(builds)
}

/// Adds a build to the list of the site `host` (the file is replaced as a whole, mode 0600).
///
/// # Errors
///
/// As [`read`]: a list that is damaged is never written over.
pub fn record(home: &Path, host: &str, build: Build) -> Result<()> {
    let path = file(home, host)?;
    make_private_folder(&path)?;
    // Two runs that make a build of one site at the same moment each add their line: the list is read, changed and written under a lock.
    let _lock = filelock::hold(&filelock::beside(&path))?;
    let mut builds = read(home, host)?;
    builds.push(build);
    let surplus = builds.len().saturating_sub(MAX_BUILDS);
    let mut text = format!("{BUILDS_HEADER}\n");
    for kept in builds.iter().skip(surplus) {
        text.push_str(&format!("build {} {} {}\n", kept.version, hex(&kept.root), kept.time));
    }
    replace_private(&file(home, host)?, text.as_bytes())
}

/// The highest version of `host` that this computer built.
///
/// # Errors
///
/// As [`read`].
pub fn highest(home: &Path, host: &str) -> Result<Option<u64>> {
    Ok(read(home, host)?.iter().map(|build| build.version).max())
}

/// Makes the folder of `path` (mode 0700 where the system has modes).
fn make_private_folder(path: &Path) -> Result<()> {
    if let Some(folder) = path.parent() {
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(folder).map_err(|error| SdtError::io(format!("{}: {error}", folder.display())))?;
    }
    Ok(())
}

/// Writes `bytes` to `path` so that a reader sees the old file or the new one: the bytes go to a file next to it (mode 0600 where the
/// system has modes), which is renamed over `path`.
fn replace_private(path: &Path, bytes: &[u8]) -> Result<()> {
    let io = |path: &Path, error: &std::io::Error| SdtError::io(format!("{}: {error}", path.display()));
    make_private_folder(path)?;
    let name = path.file_name().map_or_else(|| "list".to_string(), |name| name.to_string_lossy().to_string());
    let temp = path.with_file_name(format!(".{name}.part-{}", std::process::id()));
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let result = (|| {
        let mut file = options.open(&temp).map_err(|error| io(&temp, &error))?;
        file.write_all(bytes).and_then(|()| file.sync_all()).map_err(|error| io(&temp, &error))?;
        drop(file);
        fs::rename(&temp, path).map_err(|error| io(path, &error))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

/// The ledger of this computer: the id of a host is kept in the folder of azproxy, the builds are the list of the host.
#[derive(Clone, Copy, Debug)]
pub struct LocalLedger<'a> {
    /// The folder of azproxy.
    pub home: &'a Path,
}

fn first_host(meta: &SiteMeta) -> Result<&str> {
    meta.site.hosts.first().map(String::as_str).ok_or_else(|| SdtError::input("sdt-toml-hosts", "sdt.toml [site] hosts names no host: write the host of the site, for example hosts = [\"pages.example.org\"]"))
}

impl Ledger for LocalLedger<'_> {
    fn site_id(&mut self, meta: &SiteMeta) -> Result<[u8; 16]> {
        proxy::host_site_id(self.home, first_host(meta)?, &mut OsRng)
    }

    fn highest_version(&mut self, meta: &SiteMeta) -> Result<Option<u64>> {
        highest(self.home, first_host(meta)?)
    }
}

#[cfg(test)]
#[path = "builds_test.rs"]
mod tests;
