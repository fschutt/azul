//! `put`, `get`, `ls` and `rm`: files and streams to and from the drive. The work is
//! `azul_storage::verbs`; this module reads the arguments, picks the keys, and writes the answer.

use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

use azlin_drop::stream::StreamMeta;
use azul_storage::{
    key::local_file_name,
    shortcuts::{self, FileServers},
    verbs::{
        self,
        stream::{copy_object, open_stream, put_stream, Copied, Opened, StreamOptions, Unopened},
        Control, OpsErrorKind,
    },
    xfer::repositories::{can_come, can_come_into},
};
use serde_json::json;

use super::{
    exit::{self, from_ops, Failure},
    keys, perm, session, timefmt, Ctx,
};

/// The most entries `ls` shows. A listing that is cut says so.
pub const LS_MAX: usize = 100_000;

/// The tool line of the record inside a sealed object.
fn tool() -> String {
    format!("azdrive {}", env!("CARGO_PKG_VERSION"))
}

fn last_name(key: &str) -> &str {
    key.trim_end_matches('/').rsplit('/').next().unwrap_or("")
}

/// The folder a key is in, as the set of the record: its last name, or empty at the root.
fn set_of(key: &str) -> &str {
    key.rsplit_once('/').map_or("", |(folder, _)| last_name(folder))
}

fn open_source(path: &str) -> Result<fs::File, Failure> {
    let meta = match fs::metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(Failure::new(exit::REFUSED, "file-missing", format!("put: {path} is not there")));
        }
        Err(e) => return Err(Failure::io(&format!("put: {path}"), &e)),
    };
    if meta.is_dir() {
        return Err(Failure::new(
            exit::REFUSED,
            "is-folder",
            format!("put: {path} is a folder. Send a folder as one stream: tar -C {path} -c . | azdrive put - NAME.tar"),
        ));
    }
    fs::File::open(path).map_err(|e| Failure::io(&format!("put: {path}"), &e))
}

/// `azdrive put <path|-> <remote>`
///
/// # Errors
///
/// A failure with the exit status of its cause (see `azdrive help exit-codes`).
pub fn put(cx: &mut Ctx<'_, '_>) -> Result<(), Failure> {
    let [source, remote] = cx.parsed.positionals.as_slice() else {
        return Err(Failure::usage("put: needs a path (or -) and a remote name. Try: azdrive put --help"));
    };
    let plain = cx.parsed.has("plain");
    let deflate = match cx.parsed.value("compress") {
        None | Some("deflate") => true,
        Some("none") => false,
        Some(other) => {
            return Err(Failure::usage(format!("put: --compress takes none or deflate, not \"{other}\"")));
        }
    };
    let mut name = remote.clone();
    if name.ends_with('/') {
        if source == "-" {
            return Err(Failure::usage("put: standard input has no file name. Name the object, for example backups/db.dump"));
        }
        let file = Path::new(source)
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| Failure::usage(format!("put: {source} has no file name. Name the object")))?;
        name.push_str(file);
    }
    let key = session::remote_key(cx.settings, &name)?;
    let recipient = if plain { None } else { Some(keys::recipient(cx.settings)?) };
    let mut file = if source == "-" { None } else { Some(open_source(source)?) };
    let session = session::open(cx.settings, cx.parts)?;
    let created = cx.parts.clock.now();
    let kind = cx.parsed.value("kind").unwrap_or("raw");
    let engine = if source == "-" { "stdin" } else { "file" };
    let meta = StreamMeta::new(set_of(&key), created, engine, kind, &tool(), &cx.parts.host);
    let mut options = StreamOptions::new(meta);
    options.deflate = deflate;
    options.create_only = cx.parsed.has("create-only");
    let mut first = Vec::new();
    let mut piped;
    let input: &mut dyn Read = match file.as_mut() {
        Some(file) => file,
        None => {
            // A program that failed before it wrote a byte looks like this: its empty output must not
            // take the place of the object that is there.
            Read::take(&mut *cx.io.stdin, 1)
                .read_to_end(&mut first)
                .map_err(|e| Failure::io("standard input", &e))?;
            if first.is_empty() {
                return Err(Failure::new(
                    exit::TOOL_FAILED,
                    "empty-input",
                    "put: standard input is empty, so nothing was stored. The program before the pipe failed, or it had nothing to say",
                ));
            }
            piped = first.as_slice().chain(&mut *cx.io.stdin);
            &mut piped
        }
    };
    let report = put_stream(
        session.handle.drive(),
        input,
        &key,
        recipient.as_ref().map(|(_, public)| public),
        &options,
        &mut *cx.parts.entropy,
        &Control::none(),
    )
    .map_err(|e| from_ops(&e, "put"))?;
    if cx.settings.json {
        return cx.print_json(&json!({
            "ok": true,
            "command": "put",
            "path": report.path,
            "bytes": report.bytes,
            "stored": report.stored,
            "sha256": report.sha256,
            "sealed": report.sealed,
            "key_id": report.key_id,
            "etag": report.etag,
        }));
    }
    let how = match &report.key_id {
        Some(id) => format!("sealed to key {}", id.get(..8).unwrap_or(id)),
        None => "stored as it is, not sealed".to_string(),
    };
    cx.note(&format!(
        "put {}: {} read, {} stored, {how}, sha256 {}",
        session::shown(cx.settings, &report.path),
        timefmt::size(report.bytes),
        timefmt::size(report.stored),
        report.sha256
    ));
    Ok(())
}

/// Where `get` writes.
enum Target {
    Stdout,
    File(PathBuf),
}

fn target_of(key: &str, dest: Option<&String>) -> Result<Target, Failure> {
    let name = || {
        local_file_name(key).ok_or_else(|| Failure::usage(format!("get: \"{key}\" gives no name for a file here. Name the file: azdrive get <remote> FILE")))
    };
    match dest.map(String::as_str) {
        Some("-") => Ok(Target::Stdout),
        None => Ok(Target::File(PathBuf::from(name()?))),
        Some(path) => {
            let path = Path::new(path);
            if path.is_dir() || path.as_os_str().to_string_lossy().ends_with('/') {
                Ok(Target::File(path.join(name()?)))
            } else {
                Ok(Target::File(path.to_path_buf()))
            }
        }
    }
}

/// What a `get` wrote.
enum Got {
    Opened(Opened),
    Copied(Copied),
}

/// `azdrive get <remote> [<path|->]`
///
/// # Errors
///
/// A failure with the exit status of its cause (see `azdrive help exit-codes`).
pub fn get(cx: &mut Ctx<'_, '_>) -> Result<(), Failure> {
    let (remote, dest) = match cx.parsed.positionals.as_slice() {
        [remote] => (remote, None),
        [remote, dest] => (remote, Some(dest)),
        _ => return Err(Failure::usage("get: needs a remote name and, if you like, a path or -. Try: azdrive get --help")),
    };
    let key = session::remote_key(cx.settings, remote)?;
    if key.ends_with('/') {
        return Err(Failure::usage(format!("get: \"{remote}\" is a folder. get reads one object; azdrive ls shows what is in it")));
    }
    let raw = cx.parsed.has("raw");
    let secret = match (&cx.settings.secret_file, raw) {
        (Some(path), false) => Some(keys::load_secret(path)?),
        _ => None,
    };
    let target = target_of(&key, dest)?;
    let session = session::open(cx.settings, cx.parts)?;
    let drive = session.handle.drive();
    // With a key only a sealed object is taken. The storage can put any other object under the name.
    let read = |out: &mut dyn Write| -> Result<Got, Failure> {
        let control = Control::none();
        match &secret {
            Some(secret) => open_stream(drive, &key, out, secret, &control).map(Got::Opened),
            None if raw => copy_object(drive, &key, out, Unopened::AsStored, &control).map(Got::Copied),
            None => copy_object(drive, &key, out, Unopened::NotSealed, &control).map(Got::Copied),
        }
        .map_err(|e| from_ops(&e, "get"))
    };
    let (got, shown_to) = match target {
        Target::Stdout => (read(&mut *cx.io.stdout)?, "-".to_string()),
        Target::File(path) => {
            let refused = |code: &str, why: &dyn std::fmt::Display| Failure::new(exit::REFUSED, code, format!("get: {} is not written: {why}", path.display()));
            can_come(&path).map_err(|why| refused("git-settings", &why))?;
            let mut part = perm::PartFile::create(&path, 0o600, cx.parsed.has("force"))?;
            let got = read(part.writer())?;
            let mut whole = fs::File::open(part.path()).map_err(|why| Failure::io(&part.path().display().to_string(), &why))?;
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            shortcuts::can_come(&name, &mut whole, &FileServers::default()).map_err(|why| refused("shortcut", &why))?;
            drop(whole);
            part.commit_if(&|folder, name| can_come_into(folder, name).map_err(|why| refused("git-settings", &why)))?;
            (got, path.display().to_string())
        }
    };
    let (summary, path, bytes, sha256, checked) = match &got {
        Got::Opened(o) => (
            json!({
                "ok": true, "command": "get", "path": o.path, "to": shown_to, "bytes": o.bytes, "stored": o.stored,
                "sealed": true, "sha256": o.sha256, "key_id": o.key_id, "meta": o.meta,
            }),
            &o.path,
            o.bytes,
            &o.sha256,
            "opened and checked",
        ),
        Got::Copied(c) => (
            json!({
                "ok": true, "command": "get", "path": c.path, "to": shown_to, "bytes": c.bytes, "stored": c.bytes,
                "sealed": false, "sha256": c.sha256, "key_id": null, "meta": null,
            }),
            &c.path,
            c.bytes,
            &c.sha256,
            "stored as it was",
        ),
    };
    if cx.settings.json {
        if shown_to == "-" {
            let _ = writeln!(cx.io.stderr, "{summary}");
            return Ok(());
        }
        return cx.print_json(&summary);
    }
    cx.note(&format!("get {} -> {shown_to}: {}, {checked}, sha256 {sha256}", session::shown(cx.settings, path), timefmt::size(bytes)));
    Ok(())
}

/// `azdrive ls [<prefix>]`
///
/// # Errors
///
/// A failure with the exit status of its cause (see `azdrive help exit-codes`).
pub fn ls(cx: &mut Ctx<'_, '_>) -> Result<(), Failure> {
    let arg = match cx.parsed.positionals.as_slice() {
        [] => "",
        [one] => one.as_str(),
        _ => return Err(Failure::usage("ls: takes one prefix. Try: azdrive ls --help")),
    };
    let mut prefix = session::remote_prefix(cx.settings, arg)?;
    if !prefix.is_empty() && !prefix.ends_with('/') {
        prefix.push('/');
    }
    let session = session::open(cx.settings, cx.parts)?;
    let listing = verbs::list(session.handle.drive(), &prefix, cx.parsed.has("recursive"), LS_MAX)
        .map_err(|e| from_ops(&e, "ls"))?;
    let long = cx.parsed.has("long");
    let mut text = String::new();
    for entry in &listing.entries {
        let name = session::shown(cx.settings, &entry.path);
        if cx.settings.json {
            let line = json!({
                "path": name,
                "size": entry.size,
                "modified": entry.modified,
                "etag": entry.etag,
                "is_folder": entry.is_folder,
            });
            text.push_str(&format!("{line}\n"));
        } else if long {
            let size = if entry.is_folder { "-".to_string() } else { timefmt::size(entry.size) };
            let when = entry.modified.map_or_else(|| "-".to_string(), timefmt::utc);
            text.push_str(&format!("{size:>10}  {when:<19}  {name}\n"));
        } else {
            text.push_str(name);
            text.push('\n');
        }
    }
    cx.print(&text)?;
    if listing.truncated {
        let _ = writeln!(
            cx.io.stderr,
            "azdrive: ls: the listing is cut at {LS_MAX} entries. Give a longer prefix"
        );
    }
    Ok(())
}

/// `azdrive rm <remote>...`
///
/// # Errors
///
/// A failure with the exit status of its cause (see `azdrive help exit-codes`).
pub fn rm(cx: &mut Ctx<'_, '_>) -> Result<(), Failure> {
    if cx.parsed.positionals.is_empty() {
        return Err(Failure::usage("rm: needs at least one remote name. Try: azdrive rm --help"));
    }
    let recursive_flag = cx.parsed.has("recursive");
    let yes = cx.parsed.has("yes");
    let mut keys_to_remove = Vec::new();
    for name in &cx.parsed.positionals {
        let mut key = session::remote_key(cx.settings, name)?;
        let recursive = recursive_flag || key.ends_with('/');
        if recursive && !key.ends_with('/') {
            key.push('/');
        }
        if recursive && !yes {
            return Err(Failure::usage(format!(
                "rm: \"{name}\" removes everything under it. Say so with --yes"
            )));
        }
        keys_to_remove.push((key, recursive));
    }
    let session = session::open(cx.settings, cx.parts)?;
    let mut removed = 0u64;
    let mut missing = Vec::new();
    let mut failed = Vec::new();
    for (key, recursive) in &keys_to_remove {
        match verbs::remove(session.handle.drive(), key, *recursive, &Control::none()) {
            Ok(report) => {
                removed += report.removed;
                failed.extend(report.failed);
            }
            Err(e) if e.kind == OpsErrorKind::NotFound && cx.parsed.has("force") => {
                missing.push(key.clone());
            }
            Err(e) => return Err(from_ops(&e, "rm")),
        }
    }
    if cx.settings.json {
        cx.print_json(&json!({
            "ok": failed.is_empty(),
            "command": "rm",
            "removed": removed,
            "missing": missing,
            "failed": failed,
        }))?;
    } else {
        cx.note(&format!("rm: removed {removed} object{}", if removed == 1 { "" } else { "s" }));
    }
    if let Some(first) = failed.first() {
        return Err(Failure::new(
            exit::FAILED,
            "partial",
            format!("rm: {} object(s) were left. The first: {}: {}", failed.len(), first.path, first.message),
        ));
    }
    Ok(())
}

#[cfg(test)]
#[path = "files_test.rs"]
mod files_test;
