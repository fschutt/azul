//! The key files, and `azdrive keygen`.
//!
//! A backup computer holds the PUBLIC key file (`<name>.pub`) and can seal to it and never open. The SECRET key file (`<name>.key`, mode 0600) belongs to the owner,
//! on a computer that is not a server, and is the only way to read what the servers sealed.
//! Both are the strongest suite of this version: X25519 and ML-KEM-1024 together.

use std::path::{Path, PathBuf};

use azlin_drop::{secretfile, DropError, DropPublic, DropPublicRecord, DropSecret};
use serde::Deserialize;
use serde_json::json;

use super::{
    config::{self, Settings},
    exit::{self, Failure},
    perm::{self, OpenFile},
    Ctx,
};

/// The longest name of a key pair.
pub const NAME_CHARS_MAX: usize = 64;
/// The version of a public key file.
const PUBLIC_FILE_VERSION: u32 = 1;
/// The most bytes of a public key file that are read.
const PUBLIC_FILE_MOST: u64 = 1024 * 1024;
/// The marker the files this program wrote carry, so that logout removes only these.
pub static WRITTEN_BY: &str = "azdrive login";

/// A public key file, without the fields that say who wrote it.
#[derive(Deserialize)]
struct PublicFile {
    version: u32,
    drop: DropPublicRecord,
}

/// The key in the bytes of a public key file, or a code.
fn read_public(bytes: &[u8]) -> Result<DropPublic, String> {
    let file: PublicFile = serde_json::from_slice(bytes).map_err(|_| "drop-file-bad:json".to_string())?;
    if file.version != PUBLIC_FILE_VERSION {
        return Err("drop-file-bad:version".to_string());
    }
    file.drop.to_public().map_err(|why| match &why {
        DropError::UnknownSuite(_) => why.code(),
        DropError::BadRecord(field) => format!("drop-file-bad:{field}"),
        _ => "drop-key-bad".to_string(),
    })
}

fn bad_key(code: &str, path: &Path) -> Failure {
    let what = match code {
        "drop-file-bad:json" => "is not a public key file".to_string(),
        "drop-file-bad:version" => "is of a newer version than this program reads".to_string(),
        "drop-file-bad:size" => "is too large".to_string(),
        "drop-key-bad" => "does not hold a valid public key".to_string(),
        other if other.starts_with("drop-suite-unknown") => {
            "is sealed to a suite this version does not know".to_string()
        }
        other => format!("is not usable (code {other})"),
    };
    Failure::config(code, format!("the public key file {} {what}", path.display()))
}

/// The public key in a file written by `keygen`.
///
/// # Errors
///
/// A failure (2 for a file that is not there, 78 for one that others can change and for one that is not a public key).
pub fn load_recipient(path: &Path) -> Result<DropPublic, Failure> {
    recipient_in(&OpenFile::open(path)?, path)
}

/// The public key in a file that is open already; `path` names it in a message.
fn recipient_in(file: &OpenFile<'_>, path: &Path) -> Result<DropPublic, Failure> {
    // Whoever can put a key of his own there reads every backup from then on.
    file.check_not_writable("backups are sealed to the key in it")?;
    let bytes = file.read(PUBLIC_FILE_MOST)?;
    read_public(&bytes).map_err(|code| bad_key(&code, path))
}

/// The secret key in a file written by `keygen`. The file must not be readable by others.
///
/// # Errors
///
/// A failure (2 for a file that is not there, 78 for one that is too open or not a secret key).
pub fn load_secret(path: &Path) -> Result<DropSecret, Failure> {
    let file = OpenFile::open(path)?;
    file.check_private("it holds the secret key")?;
    let bytes = file.read(secretfile::MAX_FILE_BYTES as u64)?;
    secretfile::from_json(&bytes).map_err(|code| {
        Failure::config(
            &code,
            format!("the secret key file {} is not usable (code {code})", path.display()),
        )
    })
}

/// The public key to seal to: the file that was named, else the one of the login.
///
/// # Errors
///
/// A failure (78, `no-recipient`) when there is none, and the ones of [`config::open_file`] and [`load_recipient`].
pub fn recipient(settings: &Settings) -> Result<(PathBuf, DropPublic), Failure> {
    let path = settings
        .recipient_candidates()
        .into_iter()
        .find(|p| p.is_file())
        .ok_or_else(|| {
            Failure::config(
                "no-recipient",
                "there is no public key to seal to. Give --recipient FILE (made by azdrive keygen), \
or store one with azdrive login --recipient FILE. For data that is meant to stay readable, --plain"
                    .to_string(),
            )
        })?;
    let public = recipient_in(&config::open_file(&settings.vars, &path)?, &path)?;
    Ok((path, public))
}

/// The text of a public key file.
///
/// # Errors
///
/// A failure (1) when the record cannot be written.
pub fn public_file_text(public: &DropPublic) -> Result<String, Failure> {
    let value = json!({
        "version": PUBLIC_FILE_VERSION,
        "written_by": WRITTEN_BY,
        "drop": DropPublicRecord::of(public),
    });
    serde_json::to_string_pretty(&value)
        .map(|text| format!("{text}\n"))
        .map_err(|e| Failure::new(exit::FAILED, "json", format!("the key file cannot be written: {e}")))
}

fn valid_pair_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= NAME_CHARS_MAX
        && !name.starts_with('.')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// Writes the public key and the secret key, each with its path, into `dir` for the user `me`.
pub(crate) fn write_pair(dir: &Path, me: u32, public: (&Path, &str), secret: (&Path, &str), force: bool) -> Result<(), Failure> {
    // Before either of them is written: a new public key without its secret one would seal backups that nobody can open.
    perm::make_private_dir_of(dir, me)?;
    perm::write_file(public.0, public.1.as_bytes(), 0o644, force)?;
    perm::write_file(secret.0, secret.1.as_bytes(), 0o600, force)
}

/// `azdrive keygen <name> [--dir DIR] [--force]`
///
/// # Errors
///
/// A failure (64 for a bad name, 73 for a file that is there, 74 for a disk error, 1 for a random
/// source that does not answer).
pub fn keygen(cx: &mut Ctx<'_, '_>) -> Result<(), Failure> {
    let [name] = cx.parsed.positionals.as_slice() else {
        return Err(Failure::usage("keygen: name the key pair, for example: azdrive keygen backups"));
    };
    if !valid_pair_name(name) {
        return Err(Failure::usage(format!(
            "keygen: \"{name}\" is not a name for a key pair. Use letters, digits, . _ - (at most {NAME_CHARS_MAX})"
        )));
    }
    let dir = PathBuf::from(cx.parsed.value("dir").unwrap_or("."));
    let secret_path = dir.join(format!("{name}.key"));
    let public_path = dir.join(format!("{name}.pub"));
    let force = cx.parsed.has("force");
    for path in [&secret_path, &public_path] {
        if !force && path.exists() {
            return Err(Failure::new(
                exit::CANNOT_CREATE,
                "exists",
                format!("keygen: {} is there already. It is not replaced without --force", path.display()),
            ));
        }
    }
    let (secret, public) = DropSecret::generate(&mut *cx.parts.entropy)
        .map_err(|e| exit::from_drop(&e, "keygen"))?;
    let secret_text = secretfile::to_json(&secret).map_err(|e| exit::from_drop(&e, "keygen"))?;
    let public_text = public_file_text(&public)?;
    write_pair(&dir, perm::me(), (public_path.as_path(), public_text.as_str()), (secret_path.as_path(), secret_text.as_str()), force)?;
    let key_id = public.key_id_hex();
    if cx.settings.json {
        return cx.print_json(&json!({
            "ok": true,
            "command": "keygen",
            "secret_file": secret_path.display().to_string(),
            "public_file": public_path.display().to_string(),
            "key_id": key_id,
            "suite": public.suite(),
        }));
    }
    let text = format!(
        "secret key  {} (mode 0600)\npublic key  {}\nkey id      {key_id}\n\n\
Keep the secret key off the servers. It is the only way to read what they seal.\n\
Copy the public key to every computer that makes backups.\n",
        secret_path.display(),
        public_path.display()
    );
    if cx.settings.quiet {
        return Ok(());
    }
    cx.print(&text)
}
