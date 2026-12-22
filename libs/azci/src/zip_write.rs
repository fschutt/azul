//! A zip file of a folder, for the calls that GitHub answers with one: the artifacts and the logs of a run.
//!
//! Files and folders only: a link leads out of the folder and is an error. One file has less than 4 GiB, and so has the whole.

use std::{
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom, Write},
    path::Path,
};

use flate2::{write::DeflateEncoder, Compression, Crc};

const MOST_FILES: usize = 65_000;
const MOST_BYTES: u64 = u32::MAX as u64 - (64 << 20);
/// The names are UTF-8.
const FLAGS: u16 = 1 << 11;

struct Entry {
    name: String,
    crc: u32,
    packed: u32,
    size: u32,
    at: u32,
    runs: bool,
}

/// Counts what goes through and sums it up.
struct Summed<R> {
    from: R,
    crc: Crc,
}

impl<R: Read> Read for Summed<R> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        let got = self.from.read(into)?;
        self.crc.update(&into[..got]);
        Ok(got)
    }
}

fn header(signature: u32, entry: &Entry) -> Vec<u8> {
    let mut out = signature.to_le_bytes().to_vec();
    if signature == 0x0201_4b50 {
        // made on a Unix, so that a program stays one
        out.extend((3u16 << 8 | 20).to_le_bytes());
    }
    // 20: deflate; no time: 1 January 1980
    for word in [20, FLAGS, 8, 0, 0x21] {
        out.extend(word.to_le_bytes());
    }
    for word in [entry.crc, entry.packed, entry.size] {
        out.extend(word.to_le_bytes());
    }
    out.extend((entry.name.len() as u16).to_le_bytes());
    out.extend(0u16.to_le_bytes());
    out
}

/// Writes the files below `folder` into `to`, in the order of their names, and says how long the zip is.
pub fn folder(folder: &Path, to: &mut File) -> Result<u64, String> {
    let mut names: Vec<String> = Vec::new();
    walk(folder, "", &mut names)?;
    names.sort();
    let mut entries = Vec::new();
    let failed = |e: io::Error| format!("the zip of {}: {e}", folder.display());
    for name in names {
        let path = folder.join(&name);
        let mut from = File::open(&path).map_err(|e| crate::fsio::io_error(&path, &e))?;
        let meta = from.metadata().map_err(|e| crate::fsio::io_error(&path, &e))?;
        let at = to.stream_position().map_err(failed)?;
        if meta.len() > MOST_BYTES || at > MOST_BYTES {
            return Err(format!("{} is too large for a zip", folder.display()));
        }
        #[cfg(unix)]
        let runs = std::os::unix::fs::PermissionsExt::mode(&meta.permissions()) & 0o100 != 0;
        #[cfg(not(unix))]
        let runs = false;
        let mut entry = Entry { name, crc: 0, packed: 0, size: 0, at: at as u32, runs };
        to.write_all(&header(0x0403_4b50, &entry)).and_then(|()| to.write_all(entry.name.as_bytes())).map_err(failed)?;
        let start = to.stream_position().map_err(failed)?;
        let mut summed = Summed { from: (&mut from).take(MOST_BYTES), crc: Crc::new() };
        let mut packer = DeflateEncoder::new(&mut *to, Compression::fast());
        let size = io::copy(&mut summed, &mut packer).map_err(failed)?;
        packer.finish().map_err(failed)?;
        let end = to.stream_position().map_err(failed)?;
        if end > MOST_BYTES {
            return Err(format!("{} is too large for a zip", folder.display()));
        }
        (entry.crc, entry.packed, entry.size) = (summed.crc.sum(), (end - start) as u32, size as u32);
        to.seek(SeekFrom::Start(at)).and_then(|_| to.write_all(&header(0x0403_4b50, &entry))).and_then(|()| to.seek(SeekFrom::Start(end))).map_err(failed)?;
        entries.push(entry);
    }
    let start = to.stream_position().map_err(failed)?;
    for entry in &entries {
        let mode: u32 = if entry.runs { 0o100_755 } else { 0o100_644 };
        let mut out = header(0x0201_4b50, entry);
        // no comment, disk 0, no kind of text, the mode of the file, where it begins
        out.extend([0u8; 6]);
        out.extend((mode << 16).to_le_bytes());
        out.extend(entry.at.to_le_bytes());
        out.extend(entry.name.as_bytes());
        to.write_all(&out).map_err(failed)?;
    }
    let end = to.stream_position().map_err(failed)?;
    let mut out = 0x0605_4b50u32.to_le_bytes().to_vec();
    out.extend([0u8; 4]);
    out.extend((entries.len() as u16).to_le_bytes());
    out.extend((entries.len() as u16).to_le_bytes());
    out.extend(((end - start) as u32).to_le_bytes());
    out.extend((start as u32).to_le_bytes());
    out.extend(0u16.to_le_bytes());
    to.write_all(&out).and_then(|()| to.flush()).map_err(failed)?;
    to.stream_position().map_err(failed)
}

fn walk(root: &Path, below: &str, names: &mut Vec<String>) -> Result<(), String> {
    let here = root.join(below);
    for entry in fs::read_dir(&here).map_err(|e| crate::fsio::io_error(&here, &e))? {
        let entry = entry.map_err(|e| crate::fsio::io_error(&here, &e))?;
        let name = entry.file_name().into_string().map_err(|_| "the name of a file is not UTF-8".to_string())?;
        let name = if below.is_empty() { name } else { format!("{below}/{name}") };
        let kind = entry.file_type().map_err(|e| crate::fsio::io_error(&here, &e))?;
        if kind.is_dir() {
            walk(root, &name, names)?;
        } else if kind.is_file() && name.len() <= usize::from(u16::MAX) {
            names.push(name);
        } else {
            return Err(format!("{name} is no file"));
        }
        if names.len() > MOST_FILES {
            return Err(format!("{} has more than {MOST_FILES} files", root.display()));
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "zip_write_test.rs"]
mod tests;
