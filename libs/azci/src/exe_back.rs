//! The files that a program of another machine wrote, on their way back.
//!
//! The program had the folder `work` for itself, so a name in it can lead elsewhere: a file can be a link to a key of azci, and `work` itself can be a
//! junction to another folder. So azci copies what changed, through open folders and only plain files (`step_read`), into a folder that the program never
//! had, `back`. That one takes the place of `work`, and what the program had is removed. Whoever reads the files after that reads those of azci.
//!
//! All of it happens after the last process of the job has ended.

use std::{
    collections::BTreeMap,
    fs,
    io::Read,
    path::Path,
    time::{Duration, Instant},
};

use azul_crypto::hash::{HashAlg, Hasher};

use crate::{
    fsio::io_error,
    step_read::{self, Folder, Stands, MOST_DEEP},
};

const BACK: &str = "back";
const SPENT: &str = "spent";
/// The most names of files in one message.
const NAMED: usize = 3;
const PATIENCE: Duration = Duration::from_secs(10);

/// The size and the hash of each file, before the program ran.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Came(BTreeMap<String, (u64, Vec<u8>)>);

/// What went back.
#[derive(Debug, Default, PartialEq, Eq)]
#[must_use]
pub struct Back {
    pub files: Vec<String>,
    /// What stood there and is no plain file, by its name.
    pub left_out: Vec<String>,
}

impl Back {
    /// What a person is told of the names that stayed behind.
    pub fn sentence(&self) -> Option<String> {
        let (first, more) = (self.left_out.iter().take(NAMED).map(String::as_str).collect::<Vec<&str>>().join(", "), self.left_out.len().saturating_sub(NAMED));
        match (self.left_out.is_empty(), more) {
            (true, _) => None,
            (false, 0) => Some(format!("left out, since it is no plain file: {first}")),
            (false, more) => Some(format!("left out, since they are no plain files: {first} and {more} more")),
        }
    }
}

/// Goes through a folder of a job and gives each plain file to `file`; the names of everything else come back.
fn each_file(root: &Path, file: &mut dyn FnMut(String, step_read::Open) -> Result<(), String>) -> Result<Vec<String>, String> {
    let Stands::Folder(top) = step_read::below(root, "")? else { return Err(format!("{} is no folder", root.display())) };
    let (mut todo, mut left_out): (Vec<(Folder, String, usize)>, _) = (vec![(top, String::new(), 0)], Vec::new());
    while let Some((folder, before, deep)) = todo.pop() {
        for name in folder.names()? {
            let Some(text) = name.to_str() else {
                left_out.push(format!("{before}{}", name.to_string_lossy()));
                continue;
            };
            let path = format!("{before}{text}");
            match folder.at(&name)? {
                Stands::File(open) => file(path, open)?,
                Stands::Folder(_) if deep >= MOST_DEEP => return Err(format!("{path}: more than {MOST_DEEP} folders inside each other")),
                Stands::Folder(inner) => todo.push((inner, format!("{path}/"), deep + 1)),
                Stands::Link(_) | Stands::Other(_) => left_out.push(path),
                // the program has ended, so this file should still be there: it stood in the list a moment ago
                Stands::Nothing => return Err(format!("{path} went away while it was read")),
            }
        }
    }
    Ok(left_out)
}

fn hash(open: step_read::Open) -> Result<Vec<u8>, String> {
    let (mut from, mut hasher, mut part) = (open.bytes(), Hasher::new(HashAlg::Sha256), vec![0u8; 1 << 16]);
    loop {
        match from.read(&mut part).map_err(|e| e.to_string())? {
            0 => return Ok(hasher.finalize().bytes),
            n => hasher.update(&part[..n]),
        }
    }
}

/// Looks at the files that came, before the program starts.
pub fn came(work: &Path) -> Result<Came, String> {
    let mut came = Came::default();
    let odd = each_file(work, &mut |name, open| {
        let size = open.size;
        came.0.insert(name, (size, hash(open)?));
        Ok(())
    })?;
    match odd.first() {
        None => Ok(came),
        Some(odd) => Err(format!("{odd} is no plain file")),
    }
}

/// Copies the files of `work` that are new or have other bytes than those that `came` into the folder `back` of the job, at most `megabytes` of them.
pub fn take(job: &Path, work: &Path, came: &Came, megabytes: u64, most: usize) -> Result<Back, String> {
    let to = job.join(BACK);
    crate::private::make_folder(&to).map_err(|e| io_error(&to, &e))?;
    let (mut files, mut room) = (Vec::new(), megabytes << 20);
    let left_out = each_file(work, &mut |name, open| {
        if let Some((_, before)) = came.0.get(&name).filter(|(size, _)| *size == open.size) {
            // the look takes the bytes out of its handle, so it has one of its own
            if hash(step_read::file(work, &name)?)? == *before {
                return Ok(());
            }
        }
        if files.len() >= most {
            return Err(format!("it wrote over {most} files, and no more go back"));
        }
        let target = to.join(&name);
        let above = target.parent().ok_or("a file without a folder")?;
        fs::create_dir_all(above).map_err(|e| io_error(above, &e))?;
        open.copy_to(&target, &mut room)?;
        files.push(name);
        Ok(())
    })?;
    files.sort_unstable();
    Ok(Back { files, left_out })
}

/// Windows moves no folder while somebody has a file in it open, and a scanner of the system often has for a moment.
fn rename(from: &Path, to: &Path) -> Result<(), String> {
    let began = Instant::now();
    loop {
        match fs::rename(from, to) {
            Err(e) if cfg!(windows) && e.kind() == std::io::ErrorKind::PermissionDenied && began.elapsed() < PATIENCE => std::thread::sleep(Duration::from_millis(100)),
            done => return done.map_err(|e| io_error(from, &e)),
        }
    }
}

/// Puts `back` in the place of `work`, an empty folder when there is none. After an error `work` is still the folder of the program, and must not be read as the result.
pub fn exchange(job: &Path) -> Result<(), String> {
    let (work, back, spent) = (job.join("work"), job.join(BACK), job.join(SPENT));
    if fs::symlink_metadata(&spent).is_err() && fs::symlink_metadata(&work).is_ok() {
        rename(&work, &spent)?;
    }
    if fs::symlink_metadata(&back).is_err() {
        crate::private::make_folder(&back).map_err(|e| io_error(&back, &e))?;
    }
    rename(&back, &work)
}

/// Removes what the program had. `remove` takes the folder of the job and a name in it.
pub fn clean(job: &Path, remove: &dyn Fn(&Path, &str) -> Result<(), String>) -> Result<(), String> {
    // both, also when the first one stays
    let (first, second) = (remove(job, SPENT), remove(job, "own"));
    first.and(second)
}

#[cfg(test)]
#[path = "exe_back_test.rs"]
mod tests;
