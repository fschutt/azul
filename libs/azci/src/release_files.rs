//! Which files of a tool store belong to a release that the release key signed.
//!
//! A release of azci or azproxy puts a signed manifest into the store next to its files. Example for azci with serial 2026122801:
//!
//! ```text
//! azci          2026122801  x86_64-unknown-linux-musl   the program
//! azci-install  2026122801  manifest                    a text with the SHA-256 and the size of every file of the release
//! azci-install  2026122801  manifest.sig                the signature of that text
//! ```
//!
//! Our own build of the mail server is in the store as `stalwart`. Its signed text `stalwart-install manifest` is the list that AzWorkspace
//! reads (`libs/workspace-core/src/stalwart_approved.rs`), and it names the archive with the source of the build as well.
//!
//! The signature of the manifest already covers these files, so `azci tool list-text` leaves them out of the signed tools list.
//! `libs/azci-tools/release_files.py` makes the same check against the live store.

use std::{
    collections::BTreeSet,
    io::{self, Write},
};

use azul_crypto::{
    hash::{HashAlg, Hasher},
    sig::VerifyKeys,
    vectors::encode_hex,
};

use crate::{
    cache_trust,
    encoding::Encoding,
    replicate::{self, field, Row, Stored, ToolSource},
    tools_list,
};

/// The largest manifest that is read.
const MOST_MANIFEST_BYTES: u64 = 1 << 20;

/// The name, version and target of a row, for example `("azci", "2026122801", "x86_64-unknown-linux-musl")`.
pub type Key = (String, String, String);

pub fn key(row: &Row) -> Key {
    let word = |column| field(row, column).to_string();
    (word("name"), word("version"), word("target"))
}

/// Passes the bytes of a file on to `out` and stops with an error at the first byte beyond `left`.
struct Capped<'a> {
    left: u64,
    out: &'a mut dyn Write,
}

impl Write for Capped<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.left = self.left.checked_sub(data.len() as u64).ok_or_else(|| io::Error::other("the file is longer than its row says"))?;
        self.out.write_all(data)?;
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

/// The SHA-256 of what is written, as a manifest names a file.
struct Sha256(Hasher);

impl Write for Sha256 {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.0.update(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Writes the plain bytes of the file of `row` to `out` and checks them against the digest of the row.
///
/// A store can hold one file twice under the same digest, plain and packed, and a web store then sends the packed copy. Example: PHP is
/// plain in the release of azproxy and packed as a tool. The packed row says how to unpack it, so that row is used when there is one.
fn read(store: &dyn ToolSource, rows: &[Row], row: &Row, size: u64, out: &mut dyn Write) -> Result<(), String> {
    let digest = field(row, "digest");
    let same = rows.iter().filter(|other| field(other, "digest") == digest).map(Stored::of).collect::<Result<Vec<_>, _>>()?;
    let stored = same.iter().find(|s| s.encoding != Encoding::Identity).or(same.first()).copied().ok_or("the store has no such row")?;
    let found = replicate::sha384(|sum| {
        let mut both = Both { first: sum, second: out };
        let capped = Capped { left: size, out: &mut both };
        replicate::write_plain(store, digest, &stored, capped)
    })?;
    if found == digest { Ok(()) } else { Err(format!("the store sent other bytes than {digest}")) }
}

/// Writes the same bytes to two places.
struct Both<'a> {
    first: &'a mut dyn Write,
    second: &'a mut dyn Write,
}

impl Write for Both<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.first.write_all(data)?;
        self.second.write_all(data)?;
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The two kinds of signed texts that name the files of a release.
enum Kind {
    /// `file <platform> <name> <sha256> <size>`
    Install,
    /// `file server <cpu> <sha256> <size> <address>`, and `source <sha256> <size> <address>`
    MailServer,
}

/// The SHA-256 and the size of each file that the manifest of `program` with `serial` names.
fn named(text: &[u8], program: &str, serial: &str) -> Result<BTreeSet<(String, u64)>, String> {
    let text = std::str::from_utf8(text).map_err(|_| "it is not text")?;
    let kind = match text.lines().next() {
        Some("azlin-install-manifest 1" | "azlin-install-manifest 2") => Kind::Install,
        Some("azlin-mail-server 1") => Kind::MailServer,
        Some(_) | None => return Err("its first line is not azlin-install-manifest 1 or 2 or azlin-mail-server 1".to_string()),
    };
    for (word, value) in [("program", program), ("serial", serial)] {
        if !text.lines().any(|line| line.split_once(' ') == Some((word, value))) {
            return Err(format!("it is not the manifest of {word} {value}"));
        }
    }
    let mut files = BTreeSet::new();
    for line in text.lines() {
        let words: Vec<&str> = line.split(' ').collect();
        let file = match (&kind, words.as_slice()) {
            (Kind::Install | Kind::MailServer, ["file", rest @ ..]) => rest.get(2..4),
            (Kind::MailServer, ["source", rest @ ..]) => rest.get(..2),
            (Kind::Install | Kind::MailServer, _) => continue,
        };
        let read = file.and_then(|words| Some((words[0].to_string(), words[1].parse().ok()?)));
        files.insert(read.ok_or_else(|| format!("this line cannot be read: {line}"))?);
    }
    Ok(files)
}

/// What the manifests in a store say about its files.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Released {
    /// The files that a signed manifest names by SHA-256 and size. They get no line in the tools list.
    pub files: BTreeSet<Key>,
    /// Files without a manifest, of a program that has one at another version. They get a line like any tool, and `azci tool list-text`
    /// names them, so that the person who signs the list sees them. Example: azci 1, which is older than the first manifest.
    pub without_manifest: BTreeSet<Key>,
}

/// Checks the files in `rows` against the signed manifest of their release.
///
/// A program version with a manifest has to be whole. These are errors that name the program and the version: a manifest without its
/// signature row or a signature without its manifest row, a wrong signature, and a file that differs from the manifest.
pub fn signed_by_their_release(store: &dyn ToolSource, rows: &[Row], release: &VerifyKeys) -> Result<Released, String> {
    let find = |name: &str, version: &str, target: &str| rows.iter().find(|row| key(row) == (name.to_string(), version.to_string(), target.to_string()));
    let mut with_manifest = BTreeSet::new();
    for (install, version, target) in rows.iter().filter(|row| tools_list::is_signed_text(row)).map(key) {
        let Some(program) = install.strip_suffix("-install") else { continue };
        let other = if target == "manifest" { "manifest.sig" } else { "manifest" };
        if find(&install, &version, other).is_none() {
            return Err(format!("{program} {version}: the store has the row {install} {target}, and the row {install} {other} is missing"));
        }
        with_manifest.insert(program.to_string());
    }
    let small = |row: &Row| {
        let mut data = Vec::new();
        read(store, rows, row, MOST_MANIFEST_BYTES, &mut data).map(|()| data)
    };
    let mut found = Released::default();
    for row in rows.iter().filter(|row| !tools_list::is_signed_text(row)) {
        let (name, version, target) = key(row);
        let install = format!("{name}-install");
        let (Some(manifest), Some(signature)) = (find(&install, &version, "manifest"), find(&install, &version, "manifest.sig")) else {
            if with_manifest.contains(&name) {
                found.without_manifest.insert((name, version, target));
            }
            continue;
        };
        let at = |why: String| format!("the manifest of {name} {version}: {why}");
        let text = small(manifest).map_err(at)?;
        cache_trust::verify_release_text("manifest", &text, &small(signature).map_err(at)?, release, MOST_MANIFEST_BYTES as usize).map_err(at)?;
        let files = named(&text, &name, &version).map_err(at)?;
        let size = row.get("size").and_then(serde_json::Value::as_u64).unwrap_or(0);
        let mut sum = Sha256(Hasher::new(HashAlg::Sha256));
        read(store, rows, row, size, &mut sum).map_err(|why| format!("{name} {version} ({target}): {why}"))?;
        if !files.contains(&(encode_hex(&sum.0.finalize().bytes), size)) {
            return Err(format!("{name} {version} ({target}): the signed manifest of this version names other files"));
        }
        found.files.insert((name, version, target));
    }
    Ok(found)
}

#[cfg(test)]
#[path = "release_files_test.rs"]
mod tests;
