//! The old sealed container read once and written as a zip `.sdt` (design section 4, "Migration"): `azproxy package OLD.sdt NEW.sdt`
//! opens the old file with the owner's slot, writes a minimal `sdt.toml` (the kind `static`, or `client-run` when the old file
//! declares an app; the hosts the caller names; defaults everywhere) and the zip, signed with the same owner key so that the publisher
//! id stays. The site id and the version are taken over, so a proxy takes the new file as the next version of the same site.
//!
//! The old file is read under the same caps as a zip: the lengths of all bodies are added before any body is read (a signed old file
//! of 100,000 rows that name one 128 MiB body would otherwise be 12.8 TB of files), and each body is counted again when it is read.

use std::io::Write;

use azul_crypto::rng::Rng;

use crate::{
    app::Network,
    error::{Result, SdtError},
    keys::OwnerKeys,
    limits::{bytes_text, raise_text, Limits},
    manifest::{Body, Manifest},
    reader::Container,
    sdtfile::{self, quote, Build, FileInput, Written},
    source::{Content, ReadAt},
    zip::Compress,
};

/// What the conversion needs besides the old file.
#[derive(Clone, Debug)]
pub struct Conversion<'a> {
    /// The hosts of the site (the old file does not name them): 1 to 8 host names.
    pub hosts: &'a [String],
    /// The version of the new file. `None`: the version of the old file, which a later build raises.
    pub version: Option<u64>,
    pub built_at: u64,
    pub generator: &'a str,
    pub program_version: &'a str,
}

struct OldBody<'a, S: ReadAt> {
    container: &'a Container<S>,
    body: &'a Body,
    path: &'a str,
}

impl<S: ReadAt> Content for OldBody<'_, S> {
    fn len(&self) -> Result<u64> {
        Ok(self.body.length)
    }

    fn read(&self) -> Result<Vec<u8>> {
        let bytes = self.container.read_body(self.body)?;
        if bytes.len() as u64 != self.body.length {
            return Err(SdtError::zip("sdt-zip-data", format!("the body of {} is {} bytes and its row says {}", self.path, bytes.len(), self.body.length)));
        }
        Ok(bytes)
    }
}

fn authored_text(manifest: &Manifest, how: &Conversion<'_>) -> String {
    let mut out = String::new();
    out.push_str(&format!("format = 2\nmin_azproxy = {}\n\n[site]\nname = {}\n", quote(crate::pack::LEAST_AZPROXY), quote(&manifest.name)));
    let hosts: Vec<String> = how.hosts.iter().map(|host| quote(host)).collect();
    let kind = if manifest.declared.app.is_some() { "client-run" } else { "static" };
    out.push_str(&format!("hosts = [{}]\nkind = \"{kind}\"\n\n[routes]\n", hosts.join(", ")));
    let index: Vec<String> = manifest.index.iter().map(|name| quote(name)).collect();
    out.push_str(&format!("index = [{}]\n", index.join(", ")));
    if let Some(not_found) = &manifest.not_found {
        out.push_str(&format!("not_found = {}\n", quote(not_found)));
    }
    if let Some(app) = &manifest.declared.app {
        out.push_str(&format!("\n[client.app]\nshell = {}\nstate = {{ persist = \"{}\", quota_mb = {} }}\n", quote(&app.shell), app.persist.word(), app.quota_mb));
        match &app.network {
            Network::None => out.push_str("network = \"none\"\n"),
            Network::Hosts(list) => {
                let list: Vec<String> = list.iter().map(|host| quote(host)).collect();
                out.push_str(&format!("network = [{}]\n", list.join(", ")));
            }
        }
        for runtime in &manifest.declared.runtimes {
            let requires: Vec<String> = runtime.requires.iter().map(|word| quote(word)).collect();
            out.push_str(&format!("\n[[client.runtimes]]\nid = {}\nsrc = {}\nload = \"{}\"\nrequires = [{}]\n", quote(&runtime.id), quote(&runtime.src), runtime.load.word(), requires.join(", ")));
        }
        if !manifest.declared.requires.is_empty() {
            let requires: Vec<String> = manifest.declared.requires.iter().map(|word| quote(word)).collect();
            out.push_str(&format!("\n[client]\nrequires = [{}]\n", requires.join(", ")));
        }
    }
    out
}

/// Writes the zip form of an opened old container.
///
/// # Errors
///
/// `sdt-too-large` (unpacked-bytes, entries, entry-bytes) when the old file holds more than the caps allow, `sdt-convert-body` for a row
/// without a body of the plain encoding, `sdt-toml-*` for hosts or names the new form refuses, and what the reader and the writer return.
pub fn convert<S: ReadAt, W: Write>(container: &Container<S>, how: &Conversion<'_>, owner: &OwnerKeys, limits: &Limits, rng: &mut dyn Rng, out: W) -> Result<(W, Written)> {
    let manifest = container.manifest();
    if manifest.files.len() > limits.entries {
        return Err(SdtError::cap(
            "entries",
            format!("the old file holds {} files and the limit of entries is {}", manifest.files.len(), limits.entries),
            raise_text(limits.entries as u64, manifest.files.len() as u64, Limits::hard().entries as u64, false),
            "",
        ));
    }
    let mut total = 0u64;
    let mut bodies = Vec::with_capacity(manifest.files.len());
    for row in &manifest.files {
        let body = row.identity().ok_or_else(|| SdtError::input("sdt-convert-body", format!("the row of {} has no body in the plain encoding", row.path)))?;
        if body.length > limits.entry_bytes {
            return Err(SdtError::cap(
                "entry-bytes",
                format!("{} unpacks to more than {}", row.path, bytes_text(limits.entry_bytes)),
                raise_text(limits.entry_bytes, body.length, Limits::hard().entry_bytes, true),
                "",
            ));
        }
        total = total.saturating_add(body.length);
        if total > limits.unpacked_bytes {
            return Err(SdtError::cap(
                "unpacked-bytes",
                format!("the files of the old file unpack to more than {}", bytes_text(limits.unpacked_bytes)),
                raise_text(limits.unpacked_bytes, total, Limits::hard().unpacked_bytes, true),
                "",
            ));
        }
        bodies.push((row.path.as_str(), body));
    }
    let contents: Vec<OldBody<'_, S>> = bodies.iter().map(|(path, body)| OldBody { container, body, path }).collect();
    let items: Vec<FileInput<'_>> = bodies.iter().zip(&contents).map(|((path, _), content)| FileInput { name: format!("files{path}"), content: content as &dyn Content, compress: Compress::Smallest }).collect();
    let authored = authored_text(manifest, how);
    let build = Build { authored: &authored, version: how.version.unwrap_or(manifest.version).max(1), built_at: how.built_at, until: None, generator: how.generator, site_id: manifest.site_id, program_version: how.program_version };
    sdtfile::write(out, &build, &items, owner, limits, rng)
}

#[cfg(test)]
#[path = "convert_test.rs"]
mod tests;
