//! `azproxy template init NAME DIR --download`: gets the parts of an app that its template leaves to its makers ([`azlin_sdt::parts`]) and puts
//! them into the folder of the site. A file that is there already is left as it is, so a call that was cut off goes on where it stopped: the
//! file that proves a part is written last.

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use azdrive_cli::tools::exit::{self, Failure};
use azlin_sdt::{
    error::SdtError,
    parts::{self, Part},
    text::hex,
    unzip,
};
use azul_crypto::compat::sha256;
use azul_storage::{CallLimits, HttpCall, Method, Transport};

use crate::cli::say;

/// Gets the bytes of a part and checks them.
fn fetch(transport: &dyn Transport, part: &Part, language: &str) -> Result<Vec<u8>, Failure> {
    let url = parts::fill(part.url, language);
    let call = HttpCall { method: Method::Get, url: url.clone(), headers: Vec::new(), body: Vec::new(), content_type: String::new(), limits: CallLimits::object(part.most_bytes) };
    let reply = transport.send(&call).map_err(|why| Failure::new(exit::TRY_LATER, "download", format!("{url} cannot be reached: {why}")))?;
    if reply.status == 404 && part.sha256.is_none() {
        return Err(Failure::new(exit::REFUSED, "language", format!("WordPress has no texts in the language {language:?} ({url})")));
    }
    if reply.status != 200 {
        return Err(Failure::new(exit::TRY_LATER, "download", format!("{url} answered with status {}", reply.status)));
    }
    let sum = hex(&sha256(&reply.body));
    match part.sha256 {
        Some(wanted) if wanted != sum => Err(Failure::new(exit::REFUSED, "download", format!("{url} is another file than the one that this program knows (sha256 {sum}, not {wanted}): nothing of it was used"))),
        _ => Ok(reply.body),
    }
}

/// Writes a file that is not there: whole, or not at all. Whether it was written.
fn put(path: &Path, bytes: &[u8]) -> Result<bool, SdtError> {
    let failed = |error: std::io::Error| SdtError::io(format!("{}: {error}", path.display()));
    if fs::symlink_metadata(path).is_ok() {
        return Ok(false);
    }
    let parent = path.parent().ok_or_else(|| SdtError::io("a file without a folder"))?;
    fs::create_dir_all(parent).map_err(failed)?;
    let part = parent.join(format!(".azl-part-{}", std::process::id()));
    fs::write(&part, bytes).map_err(failed)?;
    fs::rename(&part, path).map_err(failed)?;
    Ok(true)
}

/// Unpacks `bytes` into the folder `dir` of the site.
fn unpack(part: &Part, language: &str, bytes: &[u8], dir: &Path) -> Result<usize, SdtError> {
    let into = dir.join(part.into);
    let proof = dir.join(parts::fill(part.proof, language));
    let mut last: Vec<(PathBuf, Vec<u8>)> = Vec::new();
    let mut count = 0;
    unzip::each(bytes, unzip::CAPS, &mut |name, body| {
        let Some(name) = name.strip_prefix(part.strip) else { return Ok(()) };
        if !part.only.is_empty() && !part.only.iter().any(|end| name.ends_with(end)) {
            return Ok(());
        }
        if let Some((_, target)) = part.again.filter(|(from, _)| *from == name) {
            last.push((dir.join(target), body.clone()));
        }
        let target = into.join(name);
        if target == proof {
            last.push((target, body));
        } else if put(&target, &body)? {
            count += 1;
        }
        Ok(())
    })?;
    for (target, body) in last {
        count += usize::from(put(&target, &body)?);
    }
    if fs::symlink_metadata(&proof).is_err() {
        return Err(SdtError::unzip(format!("it has no {}", proof.display())));
    }
    Ok(count)
}

/// Puts the parts of the template `name` into the folder `dir`, and says each on `out`.
///
/// # Errors
///
/// A usage failure (64) for a template that has no parts, (75) for an address that does not answer, a refusal (2) for a file that is not the
/// one that is known, an IO failure (74).
pub fn get(transport: &dyn Transport, name: &str, dir: &Path, language: &str, small: bool, out: &mut dyn Write) -> Result<(), Failure> {
    let list = parts::of(name, language, small).ok_or_else(|| Failure::usage(format!("template init: the template {name} is whole, so --download has nothing to get")))?;
    for part in list {
        let what = parts::fill(part.what, language);
        if fs::symlink_metadata(dir.join(parts::fill(part.proof, language))).is_ok() {
            say(out, &format!("kept {what} (it is there already)\n"))?;
            continue;
        }
        say(out, &format!("gets {what} from {}\n", parts::fill(part.url, language)))?;
        let bytes = fetch(transport, part, language)?;
        let count = unpack(part, language, &bytes, dir).map_err(|error| crate::packager::failure_of(&what, &error))?;
        say(out, &format!("wrote {what}: {count} files\n"))?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "template_parts_test.rs"]
mod tests;
