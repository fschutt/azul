//! createrepo_c: the repodata of a folder of rpm files, a tool of the AzCI tool store.
//!
//!   createrepo_c [-q] [--general-compress-type gz|bz2|xz|zstd] [--simple-md-filenames] DIR
//!
//! The program reads every `.rpm` file below DIR (the folder `repodata` is left out) with rpmrepo_metadata 0.9.1 and writes
//! `DIR/repodata/` with primary.xml, filelists.xml, other.xml and repomd.xml. The checksums are sha256, the compression of the
//! metadata files is zstd unless `--general-compress-type` names another one. The metadata files carry their sha256 in the name
//! (`<sha256>-primary.xml.zst` and so on) and `--simple-md-filenames` keeps the bare names (`primary.xml.zst`); repomd.xml lists
//! each file with its checksum and its name, which dnf and zypper follow. The old metadata files of `DIR/repodata` are replaced.
//!
//! The input is bounded: at most 100000 rpm files below DIR, and the header of each rpm is checked against the length of its file
//! before the rpm is read, so a damaged header names the file and no large buffer is made for it.

use std::{
    env, fs,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    process::ExitCode,
};

use rpmrepo_metadata::{CompressionType, Package, PackageFileOptions, RepositoryOptions, RepositoryWriter};

const NAME: &str = "createrepo_c";
const RPMREPO_VERSION: &str = "0.9.1";
/// The most rpm files below one DIR.
const MAX_RPMS: usize = 100_000;

/// The version line, on standard output.
fn version_line() -> String {
    format!("{NAME} (azci-createrepo {}, rpmrepo_metadata {RPMREPO_VERSION})", env!("CARGO_PKG_VERSION"))
}

/// The help, on standard output.
fn help() -> String {
    format!(
        "usage: {NAME} [-q] [--general-compress-type gz|bz2|xz|zstd] [--simple-md-filenames] DIR\n\
         DIR is a folder with rpm files (up to {MAX_RPMS}); the program writes DIR/repodata (primary, filelists, other, repomd) with sha256 checksums, zstd by default.\n\
         The metadata files are named <sha256>-primary.xml.zst and so on; --simple-md-filenames names them primary.xml.zst.\n\
         {NAME} --version prints the version."
    )
}

/// What the arguments ask for.
#[derive(Debug, PartialEq)]
struct Asked {
    dir: Option<String>,
    quiet: bool,
    simple_names: bool,
    compression: CompressionType,
    version: bool,
    help: bool,
}

fn compression_named(name: &str) -> Result<CompressionType, String> {
    match name {
        "gz" | "gzip" => Ok(CompressionType::Gzip),
        "bz2" | "bzip2" => Ok(CompressionType::Bz2),
        "xz" => Ok(CompressionType::Xz),
        "zstd" => Ok(CompressionType::Zstd),
        other => Err(format!("{NAME}: the compression {other} is not known; the types are gz, bz2, xz and zstd")),
    }
}

/// `path` joined to `pwd` when `path` is relative and `pwd` is an absolute folder; any other path as it is.
fn join_pwd(path: &str, pwd: Option<&std::ffi::OsStr>) -> PathBuf {
    match pwd.map(Path::new) {
        Some(folder) if !Path::new(path).is_absolute() && folder.is_absolute() => folder.join(path),
        _ => PathBuf::from(path),
    }
}

/// The path as the program opens it. A WASI program has no working folder of its own, so a relative path is joined to $PWD, which
/// bash sets for every program it starts. Other targets open the path as it is.
fn open_path(path: &str) -> PathBuf {
    if cfg!(target_os = "wasi") {
        join_pwd(path, env::var_os("PWD").as_deref())
    } else {
        PathBuf::from(path)
    }
}

fn parse(args: &[String]) -> Result<Asked, String> {
    let mut asked = Asked { dir: None, quiet: false, simple_names: false, compression: CompressionType::Zstd, version: false, help: false };
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        match arg {
            "-q" | "--quiet" | "-v" | "--verbose" | "--no-database" => asked.quiet |= arg == "-q" || arg == "--quiet",
            "--simple-md-filenames" => asked.simple_names = true,
            "--version" => asked.version = true,
            "--help" | "-h" => asked.help = true,
            "--general-compress-type" => {
                i += 1;
                let name = args.get(i).ok_or_else(|| format!("{NAME}: --general-compress-type takes a value"))?;
                asked.compression = compression_named(name)?;
            }
            _ if arg.starts_with("--general-compress-type=") => asked.compression = compression_named(&arg["--general-compress-type=".len()..])?,
            _ if arg.starts_with('-') => {
                return Err(format!("{NAME}: the option {arg} is not part of this tool; the options are -q, --no-database, --general-compress-type and --simple-md-filenames (the tool writes no database)"));
            }
            _ if asked.dir.is_some() => return Err(format!("{NAME}: one folder at a time, got {} and {arg}", asked.dir.as_deref().unwrap_or(""))),
            _ => asked.dir = Some(arg.to_string()),
        }
        i += 1;
    }
    Ok(asked)
}

/// Every `.rpm` file below `dir`, the folder `repodata` left out, sorted; more than `max` files are an error.
fn find_rpms(dir: &Path, max: usize) -> Result<Vec<PathBuf>, String> {
    let mut found = Vec::new();
    let mut open = vec![dir.to_path_buf()];
    while let Some(folder) = open.pop() {
        let entries = fs::read_dir(&folder).map_err(|e| format!("{NAME}: cannot read {}: {e}", folder.display()))?;
        for entry in entries {
            let entry = entry.map_err(|e| format!("{NAME}: cannot read {}: {e}", folder.display()))?;
            let path = entry.path();
            let kind = entry.file_type().map_err(|e| format!("{NAME}: {}: {e}", path.display()))?;
            if kind.is_dir() {
                if path.file_name().is_some_and(|n| n != "repodata") {
                    open.push(path);
                }
            } else if path.extension().is_some_and(|e| e == "rpm") {
                if found.len() == max {
                    return Err(format!("{NAME}: more than {max} .rpm files below {}, the limit of this tool", dir.display()));
                }
                found.push(path);
            }
        }
    }
    found.sort();
    Ok(found)
}

/// The path of `file` below `dir`, with `/` between the parts, as the `location_href` of a package.
fn href_of(dir: &Path, file: &Path) -> String {
    let relative = file.strip_prefix(dir).unwrap_or(file);
    relative.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/")
}

/// Removes the metadata files of an earlier run from `repodata`, so the new files are the only ones there.
fn clear_old_metadata(repodata: &Path) -> Result<(), String> {
    let Ok(entries) = fs::read_dir(repodata) else { return Ok(()) };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let metadata = ["primary.xml", "filelists.xml", "other.xml", "repomd.xml"].iter().any(|m| name == *m || name.contains(&format!("-{m}")) || name.starts_with(&format!("{m}.")));
        if metadata && entry.file_type().is_ok_and(|t| t.is_file()) {
            fs::remove_file(entry.path()).map_err(|e| format!("{NAME}: cannot remove {}: {e}", entry.path().display()))?;
        }
    }
    Ok(())
}

/// The big-endian number at `at` of `bytes`.
fn be32(bytes: &[u8], at: usize) -> u64 {
    u64::from(u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]))
}

/// The length of an rpm header whose 16 byte intro (magic, reserved, entry count, data size) is `intro`: the intro, 16 bytes for
/// each entry and the data. The magic is checked, and the sum is made in u64.
fn header_length(intro: &[u8; 16], what: &str, shown: &str) -> Result<u64, String> {
    if intro[..3] != [0x8e, 0xad, 0xe8] {
        return Err(format!("{NAME}: {shown}: the {what} does not start with the header magic; the file is no rpm package"));
    }
    Ok(16 + be32(intro, 8) * 16 + be32(intro, 12))
}

/// Checks the lead and the two headers of the rpm at `path` against the length of the file, before the rpm crate reads the headers
/// (it makes a buffer of the size that a header names). Each failure names the file.
fn check_rpm_headers(path: &Path) -> Result<(), String> {
    let shown = path.display().to_string();
    let mut file = fs::File::open(path).map_err(|e| format!("{NAME}: cannot open {shown}: {e}"))?;
    let length = file.metadata().map_err(|e| format!("{NAME}: {shown}: {e}"))?.len();
    let mut read_at = |at: u64, buffer: &mut [u8]| -> Result<(), String> {
        file.seek(SeekFrom::Start(at)).and_then(|_| file.read_exact(buffer)).map_err(|e| format!("{NAME}: {shown}: the file ends inside an rpm header: {e}"))
    };
    let mut lead = [0u8; 96];
    if length < 96 + 16 + 16 {
        return Err(format!("{NAME}: {shown}: {length} bytes are too few for an rpm package"));
    }
    read_at(0, &mut lead)?;
    if lead[..4] != [0xed, 0xab, 0xee, 0xdb] {
        return Err(format!("{NAME}: {shown}: the file does not start with the rpm magic; the file is no rpm package"));
    }
    let mut intro = [0u8; 16];
    read_at(96, &mut intro)?;
    let signature = header_length(&intro, "signature header", &shown)?;
    // the signature header is padded to a multiple of 8 bytes
    let main_at = (96 + signature).div_ceil(8) * 8;
    if main_at + 16 > length {
        return Err(format!("{NAME}: {shown}: the signature header names {signature} bytes and the file has {length}; the file is cut or damaged"));
    }
    read_at(main_at, &mut intro)?;
    let main = header_length(&intro, "main header", &shown)?;
    if main_at + main > length {
        return Err(format!("{NAME}: {shown}: the main header names {main} bytes at {main_at} and the file has {length}; the file is cut or damaged"));
    }
    Ok(())
}

/// The metadata files of `repomd` renamed to `<sha256>-<name>`: the new text of repomd.xml and the pairs (old name, new name) of the
/// files in repodata. Each `<data>` block holds the checksum of its file and its `<location href="repodata/NAME"/>`.
fn prefix_with_checksums(repomd: &str) -> Result<(String, Vec<(String, String)>), String> {
    let mut text = String::with_capacity(repomd.len() + 256);
    let mut renames = Vec::new();
    let mut rest = repomd;
    while let Some(start) = rest.find("<data ") {
        let end = rest[start..].find("</data>").map_or(rest.len(), |e| start + e);
        let block = &rest[start..end];
        let (open, close) = ("<checksum type=\"sha256\">", "</checksum>");
        let sum = block
            .find(open)
            .and_then(|at| block[at + open.len()..].find(close).map(|len| &block[at + open.len()..at + open.len() + len]))
            .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or_else(|| format!("{NAME}: repomd.xml holds a data block without a sha256 checksum"))?;
        let marker = "<location href=\"";
        let href_at = block.find(marker).ok_or_else(|| format!("{NAME}: repomd.xml holds a data block without a location"))? + marker.len();
        let href_len = block[href_at..].find('"').ok_or_else(|| format!("{NAME}: repomd.xml holds a location that does not end"))?;
        let href = &block[href_at..href_at + href_len];
        let (folder, name) = href.rsplit_once('/').unwrap_or(("", href));
        let new_name = if name.starts_with(&format!("{sum}-")) { name.to_string() } else { format!("{sum}-{name}") };
        let new_href = if folder.is_empty() { new_name.clone() } else { format!("{folder}/{new_name}") };
        text.push_str(&rest[..start + href_at]);
        text.push_str(&new_href);
        text.push_str(&block[href_at + href_len..]);
        renames.push((name.to_string(), new_name));
        rest = &rest[end..];
    }
    text.push_str(rest);
    Ok((text, renames))
}

/// Gives the metadata files of `repodata` the names that createrepo_c gives them when `--simple-md-filenames` is absent: each file is
/// renamed to `<sha256>-<name>` and repomd.xml names the new files.
fn name_files_by_checksum(repodata: &Path) -> Result<(), String> {
    let repomd_path = repodata.join("repomd.xml");
    let repomd = fs::read_to_string(&repomd_path).map_err(|e| format!("{NAME}: cannot read {}: {e}", repomd_path.display()))?;
    let (text, renames) = prefix_with_checksums(&repomd)?;
    for (old, new) in &renames {
        fs::rename(repodata.join(old), repodata.join(new)).map_err(|e| format!("{NAME}: cannot rename {} to {new}: {e}", repodata.join(old).display()))?;
    }
    let part = repodata.join("repomd.xml.part");
    fs::write(&part, text).map_err(|e| format!("{NAME}: cannot write {}: {e}", part.display()))?;
    fs::rename(&part, &repomd_path).map_err(|e| format!("{NAME}: cannot replace {}: {e}", repomd_path.display()))
}

/// Writes the repodata of `dir`; the result is the number of packages.
fn make_repo(dir: &Path, compression: CompressionType, simple_names: bool) -> Result<usize, String> {
    let rpms = find_rpms(dir, MAX_RPMS)?;
    if rpms.is_empty() {
        return Err(format!("{NAME}: no .rpm file below {}", dir.display()));
    }
    let mut packages = Vec::with_capacity(rpms.len());
    for rpm in &rpms {
        check_rpm_headers(rpm)?;
        let options = PackageFileOptions { location_href: Some(href_of(dir, rpm)), ..Default::default() };
        let package = Package::from_file_with_options(rpm, options).map_err(|e| format!("{NAME}: {}: {e}", rpm.display()))?;
        packages.push(package);
    }
    clear_old_metadata(&dir.join("repodata"))?;
    let options = RepositoryOptions::default().compression_type(compression);
    let mut writer = RepositoryWriter::new_with_options(dir, packages.len(), options).map_err(|e| format!("{NAME}: {e}"))?;
    for package in &packages {
        writer.add_package(package).map_err(|e| format!("{NAME}: {e}"))?;
    }
    writer.finish().map_err(|e| format!("{NAME}: {e}"))?;
    if !simple_names {
        name_files_by_checksum(&dir.join("repodata"))?;
    }
    Ok(packages.len())
}

/// What the program does: the text for standard output, or the message of a failed run.
fn run(args: &[String]) -> Result<String, String> {
    let asked = parse(args)?;
    if asked.version {
        return Ok(version_line());
    }
    if asked.help || asked.dir.is_none() {
        return Ok(help());
    }
    let dir = open_path(asked.dir.as_deref().unwrap_or("."));
    if !dir.is_dir() {
        return Err(format!("{NAME}: {} is not a folder", dir.display()));
    }
    let count = make_repo(&dir, asked.compression, asked.simple_names)?;
    if asked.quiet {
        return Ok(String::new());
    }
    Ok(format!("{NAME}: {count} packages written to {}", dir.join("repodata").display()))
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    match run(&args) {
        Ok(text) => {
            if !text.is_empty() {
                println!("{text}");
            }
            ExitCode::SUCCESS
        }
        Err(why) => {
            eprintln!("{why}");
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
#[path = "main_test.rs"]
mod tests;
