//! gpg: the signing verbs of gpg for CI repositories, a tool of the AzCI tool store.
//!
//! The program reads and writes OpenPGP with sequoia-openpgp 2.6.0 (Rust backend). It takes the arguments of the gpg calls of
//! the apt and rpm repository jobs:
//!
//!   gpg --batch --import [FILE]                          a secret key from FILE or standard input, kept in the folder of the job
//!   gpg --batch --yes --armor --detach-sign -o OUT FILE  a detached signature of FILE
//!   gpg --batch --yes --clearsign -o OUT FILE            FILE as a cleartext signed message
//!   gpg --batch --armor --export                         the public key on standard output
//!
//! The keys live in `azci-keys.pgp` of the folder `--homedir DIR`, or `$GNUPGHOME`, or `$HOME/.gnupg`. A key that has no
//! passphrase signs; a key with a passphrase is named in the message. A key on a NIST curve (P-256,
//! P-384, P-521) or on Ed448 does not sign, see `signs_here`. The folder is created with the mode 0700 and the file with
//! the mode 0600 on the platforms that set modes (unix); a WASI run keeps the mode of the folder that the job made, so the job
//! makes it private (mode 0700) before `--import`.
//!
//! Source of this program and of sequoia-openpgp (LGPL-2.0-or-later): https://github.com/fschutt/azul/tree/master/libs/azci-tools/gpg-sign
//! and https://crates.io/crates/sequoia-openpgp/2.6.0; a copy of both is available on request at the address of the
//! tool store.

use std::{
    env,
    ffi::OsString,
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};

use sequoia_openpgp as openpgp;

use openpgp::{
    armor,
    cert::{Cert, CertParser},
    crypto::{mpi::PublicKey, KeyPair},
    parse::Parse,
    policy::StandardPolicy,
    serialize::{
        stream::{Armorer, Message, Signer},
        Serialize,
    },
    types::Curve,
    Result,
};

const NAME: &str = "gpg";
const SEQUOIA_VERSION: &str = "2.6.0";
const KEYRING: &str = "azci-keys.pgp";

/// The one sentence of the help about the RSA code.
const RSA_SENTENCE: &str = "The tool signs CI repositories on a native node of the owner: its RSA code is experimental and variable-time, and Ed25519 keys are the default for repositories.";

/// The version line, on standard output.
fn version_line() -> String {
    format!("{NAME} (azci-gpg-sign {}, sequoia-openpgp {SEQUOIA_VERSION}, Rust crypto backend)", env!("CARGO_PKG_VERSION"))
}

/// The help, on standard output.
fn help() -> String {
    format!(
        "usage: {NAME} [--batch] [--yes] [--armor] [--homedir DIR] [--local-user KEY] [-o OUT] VERB [FILE]\n\
         verbs: --import [FILE] (key from FILE or standard input), --detach-sign FILE, --clearsign FILE, --export [KEY], --version, --help\n\
         The folder of the keys (--homedir, $GNUPGHOME or $HOME/.gnupg) is created with the mode 0700 and the key file with the mode 0600 where the platform sets modes; a WASI run has the modes of the folder that the job made, so make it 0700 before --import.\n\
         A key on a NIST curve (P-256, P-384, P-521) or on Ed448 does not sign; Ed25519 keys do.\n\
         {RSA_SENTENCE}\n\
         The source of this program and of sequoia-openpgp (LGPL-2.0-or-later) is at https://github.com/fschutt/azul/tree/master/libs/azci-tools/gpg-sign."
    )
}

/// `path` joined to `pwd` when `path` is relative and `pwd` is an absolute folder; any other path as it is. "-" stays "-".
fn join_pwd(path: &str, pwd: Option<&std::ffi::OsStr>) -> PathBuf {
    match pwd.map(Path::new) {
        Some(folder) if path != "-" && !Path::new(path).is_absolute() && folder.is_absolute() => folder.join(path),
        _ => PathBuf::from(path),
    }
}

/// What the program reads from its surroundings, once, and passes on: the target kind, the working folder that bash sets and the
/// two variables that name the folder of the keys.
struct Place {
    wasi: bool,
    pwd: Option<OsString>,
    gnupghome: Option<OsString>,
    home: Option<OsString>,
}

impl Place {
    fn current() -> Place {
        Place { wasi: cfg!(target_os = "wasi"), pwd: env::var_os("PWD"), gnupghome: env::var_os("GNUPGHOME"), home: env::var_os("HOME") }
    }

    /// The path as the program opens it. A WASI program has no working folder of its own, so a relative path is joined to $PWD,
    /// which bash sets for every program it starts. Other targets open the path as it is.
    fn open_path(&self, path: &str) -> PathBuf {
        if self.wasi {
            join_pwd(path, self.pwd.as_deref())
        } else {
            PathBuf::from(path)
        }
    }

    /// The folder of the keys: `--homedir`, `$GNUPGHOME`, `$HOME/.gnupg`, each opened through `open_path`.
    fn home_of(&self, asked: &Asked) -> PathBuf {
        if let Some(dir) = &asked.homedir {
            return self.open_path(dir);
        }
        if let Some(dir) = &self.gnupghome {
            return self.open_path(&dir.to_string_lossy());
        }
        let home = Path::new(self.home.as_deref().unwrap_or_default());
        self.open_path(&home.join(".gnupg").to_string_lossy())
    }
}

/// What the arguments ask for.
#[derive(Debug, Default, PartialEq)]
struct Asked {
    verb: Option<&'static str>,
    armor: bool,
    yes: bool,
    homedir: Option<String>,
    local_user: Option<String>,
    output: Option<String>,
    files: Vec<String>,
}

/// The arguments of the gpg verbs this tool takes; others are named in the message. The values stay as they were typed: a file
/// name is opened through `Place::open_path`, and a key filter of `--export` is a text.
fn parse(args: &[String]) -> std::result::Result<Asked, String> {
    let mut asked = Asked::default();
    let mut i = 0;
    let value = |i: &mut usize, flag: &str| -> std::result::Result<String, String> {
        *i += 1;
        args.get(*i).cloned().ok_or_else(|| format!("gpg: {flag} takes a value"))
    };
    while i < args.len() {
        let arg = args[i].as_str();
        let verb = match arg {
            "--import" | "--fast-import" => Some("import"),
            "--detach-sign" | "-b" => Some("detach-sign"),
            "--clearsign" => Some("clearsign"),
            "--export" => Some("export"),
            "--version" => Some("version"),
            "--help" | "-h" => Some("help"),
            _ => None,
        };
        if let Some(verb) = verb {
            if asked.verb.is_some_and(|v| v != verb) {
                return Err(format!("gpg: one verb at a time: {} and --{verb}", asked.verb.unwrap_or("")));
            }
            asked.verb = Some(verb);
        } else {
            match arg {
                "--batch" | "--no-tty" | "--quiet" | "-q" | "--no-greeting" | "--no-secmem-warning" => {}
                "--yes" => asked.yes = true,
                "--armor" | "-a" | "--armour" => asked.armor = true,
                "--homedir" => asked.homedir = Some(value(&mut i, arg)?),
                "--local-user" | "-u" => asked.local_user = Some(value(&mut i, arg)?),
                "--output" | "-o" => asked.output = Some(value(&mut i, arg)?),
                _ if arg.starts_with('-') && arg != "-" => {
                    return Err(format!("gpg: the option {arg} is not part of this tool; the verbs are --import, --detach-sign, --clearsign, --export"));
                }
                _ => asked.files.push(arg.to_string()),
            }
        }
        i += 1;
    }
    Ok(asked)
}

/// A limit on what the program reads into memory: the number of bytes and the kind of input it is.
struct Cap {
    bytes: u64,
    what: &'static str,
}

/// A key as text or file (an armored RSA key with its subkeys needs about 10 KiB).
static KEY_INPUT: Cap = Cap { bytes: 1 << 20, what: "a key" };
/// The key file of the folder: the keys of one CI job.
static KEY_FILE: Cap = Cap { bytes: 4 << 20, what: "the key file of the folder" };
/// The data of a signature: a Release or repomd file is far below this.
static SIGN_INPUT: Cap = Cap { bytes: 256 << 20, what: "data to sign" };

/// The message about an input over its limit: `source`, the limit and the kind of input.
fn too_long(cap: &Cap, source: &str) -> String {
    format!("{source} is longer than {} bytes, the limit of this tool for {}", cap.bytes, cap.what)
}

/// The bytes of `reader` up to the limit; one more byte than the limit is an error that names the limit.
fn read_capped(reader: &mut dyn Read, cap: &Cap, source: &str) -> std::result::Result<Vec<u8>, String> {
    let mut data = Vec::new();
    reader.take(cap.bytes + 1).read_to_end(&mut data).map_err(|e| format!("{source}: {e}"))?;
    if data.len() as u64 > cap.bytes {
        return Err(too_long(cap, source));
    }
    Ok(data)
}

/// The bytes of the file at `path` up to the limit; the length of the file is compared first, so a file over the limit is not read.
fn read_file_capped(path: &Path, cap: &Cap, shown: &str) -> std::result::Result<Vec<u8>, String> {
    let mut file = fs::File::open(path).map_err(|e| format!("cannot open {shown}: {e}"))?;
    if file.metadata().is_ok_and(|m| m.len() > cap.bytes) {
        return Err(too_long(cap, shown));
    }
    read_capped(&mut file, cap, shown)
}

/// The keys of the folder.
fn read_keyring(home: &Path) -> Result<Vec<Cert>> {
    let path = home.join(KEYRING);
    if !path.exists() {
        return Ok(Vec::new());
    }
    let bytes = read_file_capped(&path, &KEY_FILE, &path.display().to_string()).map_err(anyhow_message)?;
    let certs: Result<Vec<Cert>> = CertParser::from_bytes(&bytes)?.collect();
    certs
}

/// The folder of the keys, with the mode 0700 where the platform sets modes: the mode is part of the call that makes the folder.
fn make_private_folder(home: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().recursive(true).mode(0o700).create(home)
    }
    #[cfg(not(unix))]
    {
        fs::create_dir_all(home)
    }
}

/// A new file with the mode 0600 where the platform sets modes: the mode is part of the call that makes the file. An older file of
/// the name is removed first, so the mode of the new file is the one named here.
fn write_private_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)?.write_all(bytes)
}

/// Writes the keys of the folder as a whole: the folder is private and the file is made private (see the help for WASI).
fn write_keyring(home: &Path, certs: &[Cert]) -> Result<()> {
    make_private_folder(home)?;
    let mut bytes = Vec::new();
    for cert in certs {
        cert.as_tsk().serialize(&mut bytes)?;
    }
    let path = home.join(KEYRING);
    let part = home.join(format!("{KEYRING}.part"));
    write_private_file(&part, &bytes)?;
    fs::rename(&part, &path)?;
    Ok(())
}

/// Adds the keys of `input` (armored or binary) to the folder. The line of each key is `fingerprint user-id`.
fn import(home: &Path, input: &[u8]) -> Result<Vec<String>> {
    let mut certs = read_keyring(home)?;
    let mut lines = Vec::new();
    for parsed in CertParser::from_bytes(input)? {
        let cert = parsed?;
        let mut line = format!("{} {}", cert.fingerprint(), cert.userids().next().map(|u| String::from_utf8_lossy(u.userid().value()).into_owned()).unwrap_or_default());
        line.push_str(if cert.is_tsk() { " (secret key)" } else { " (public key)" });
        lines.push(line);
        match certs.iter().position(|c| c.fingerprint() == cert.fingerprint()) {
            Some(at) => certs[at] = certs[at].clone().merge_public_and_secret(cert)?,
            None => certs.push(cert),
        }
    }
    if lines.is_empty() {
        return Err(openpgp::Error::MalformedCert("the input holds no key".into()).into());
    }
    write_keyring(home, &certs)?;
    Ok(lines)
}

/// The hex digits that a key name stands for: gpg takes `0x` before a key id, and spaces inside a fingerprint.
fn wanted_hex(text: &str) -> String {
    let text = text.trim();
    let text = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")).unwrap_or(text);
    text.to_ascii_uppercase().replace(' ', "")
}

/// Whether `name` (fingerprint, key id or a part of the user id) names `cert`.
fn names_cert(cert: &Cert, name: &str) -> bool {
    let wanted = wanted_hex(name);
    let by_hex = !wanted.is_empty() && (cert.fingerprint().to_hex().contains(&wanted) || cert.keyid().to_hex().contains(&wanted));
    by_hex || (!name.is_empty() && cert.userids().any(|u| String::from_utf8_lossy(u.userid().value()).contains(name)))
}

/// Whether this tool signs with a key of this kind. A signature with a NIST key (P-256, P-384, P-521) or an Ed448 key would run the
/// arithmetic of crypto-bigint 0.5, whose time depends on the secret key (RUSTSEC-2026-0387), and sequoia-openpgp 2.6.0, the newest
/// one, brings no other. The kinds named here use other crates. A kind that a later sequoia adds is refused until it is written here.
fn signs_here(key: &PublicKey) -> bool {
    match key {
        PublicKey::Ed25519 { .. } | PublicKey::RSA { .. } | PublicKey::MLDSA65_Ed25519 { .. } => true,
        PublicKey::SLHDSA128s { .. } | PublicKey::SLHDSA128f { .. } | PublicKey::SLHDSA256s { .. } => true,
        PublicKey::EdDSA { curve, .. } => *curve == Curve::Ed25519,
        _ => false,
    }
}

/// The key pair that signs: the first key with a secret that is alive, not revoked, for signing and of a kind that [`signs_here`];
/// `user` picks the key whose fingerprint, key id or user id contains it.
fn signer_of(certs: &[Cert], user: Option<&str>) -> Result<KeyPair> {
    let policy = StandardPolicy::new();
    let mut protected = Vec::new();
    let mut refused = Vec::new();
    let mut named = 0;
    for cert in certs {
        if let Some(user) = user {
            if !names_cert(cert, user) {
                continue;
            }
        }
        named += 1;
        for key in cert.keys().with_policy(&policy, None).supported().alive().revoked(false).for_signing().secret() {
            if !signs_here(key.key().mpis()) {
                refused.push((cert.fingerprint().to_hex(), key.key().pk_algo()));
                continue;
            }
            if key.key().secret().is_encrypted() {
                protected.push(cert.fingerprint().to_hex());
                continue;
            }
            return Ok(key.key().clone().parts_into_secret()?.into_keypair()?);
        }
    }
    if let Some(fingerprint) = protected.first() {
        return Err(anyhow_message(format!("the key {fingerprint} has a passphrase; this tool signs with keys that have none")));
    }
    if let Some((fingerprint, kind)) = refused.first() {
        return Err(anyhow_message(format!("this tool does not sign with the key {fingerprint} ({kind}); take an Ed25519 key")));
    }
    match user {
        Some(user) if named == 0 => Err(anyhow_message(format!("no key matches {user}; import it with --import"))),
        Some(user) => Err(anyhow_message(format!("the key {user} has no secret key for signing; import one with --import"))),
        None => Err(anyhow_message("no secret key for signing; import one with --import".to_string())),
    }
}

fn anyhow_message(text: String) -> openpgp::anyhow::Error {
    openpgp::anyhow::anyhow!(text)
}

/// A detached signature of `data`, armored when `armored`.
fn detach_sign(certs: &[Cert], user: Option<&str>, data: &[u8], armored: bool) -> Result<Vec<u8>> {
    let keypair = signer_of(certs, user)?;
    let mut out = Vec::new();
    {
        let mut message = Message::new(&mut out);
        if armored {
            message = Armorer::new(message).kind(armor::Kind::Signature).build()?;
        }
        let mut message = Signer::new(message, keypair)?.detached().build()?;
        message.write_all(data)?;
        message.finalize()?;
    }
    Ok(out)
}

/// `data` as a cleartext signed message.
fn clear_sign(certs: &[Cert], user: Option<&str>, data: &[u8]) -> Result<Vec<u8>> {
    let keypair = signer_of(certs, user)?;
    let mut out = Vec::new();
    {
        let message = Message::new(&mut out);
        let mut message = Signer::new(message, keypair)?.cleartext().build()?;
        message.write_all(data)?;
        message.finalize()?;
    }
    Ok(out)
}

/// The public keys of the folder, those that match `filters` (fingerprint, key id or user id parts) or all, armored when `armored`.
fn export(certs: &[Cert], filters: &[String], armored: bool) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    for cert in certs {
        if !(filters.is_empty() || filters.iter().any(|f| names_cert(cert, f))) {
            continue;
        }
        let public = cert.clone().strip_secret_key_material();
        if armored {
            public.armored().export(&mut out)?;
        } else {
            openpgp::serialize::Marshal::export(&public, &mut out)?;
        }
    }
    Ok(out)
}

/// Writes `bytes` to `path` (opened through `place`); an existing file needs `--yes`.
fn write_output(path: &str, bytes: &[u8], yes: bool, place: &Place) -> std::result::Result<(), String> {
    if path == "-" {
        return io::stdout().write_all(bytes).map_err(|e| format!("gpg: standard output: {e}"));
    }
    let opened = place.open_path(path);
    if !yes && opened.exists() {
        return Err(format!("gpg: {path} exists; --yes replaces it"));
    }
    fs::write(&opened, bytes).map_err(|e| format!("gpg: cannot write {path}: {e}"))
}

/// The input of a verb up to the limit `cap`: the file (opened through `place`), or standard input for `-` and for no file.
fn read_input(file: Option<&String>, stdin: &mut dyn Read, place: &Place, cap: &Cap) -> std::result::Result<Vec<u8>, String> {
    match file.map(String::as_str) {
        None | Some("-") => read_capped(stdin, cap, "standard input"),
        Some(path) => read_file_capped(&place.open_path(path), cap, path),
    }
    .map_err(|e| format!("gpg: {e}"))
}

/// What the program does in the surroundings of the process.
fn run(args: &[String], stdin: &mut dyn Read) -> std::result::Result<String, String> {
    run_in(args, stdin, &Place::current())
}

/// What the program does: the text for standard output and the text for standard error of a good run, or the message of a failed one.
fn run_in(args: &[String], stdin: &mut dyn Read, place: &Place) -> std::result::Result<String, String> {
    let asked = parse(args)?;
    let fail = |e: openpgp::anyhow::Error| format!("gpg: {e}");
    match asked.verb {
        Some("version") => Ok(version_line()),
        Some("help") | None => Ok(help()),
        Some("import") => {
            let input = read_input(asked.files.first(), stdin, place, &KEY_INPUT)?;
            let lines = import(&place.home_of(&asked), &input).map_err(fail)?;
            Ok(format!("gpg: imported {}", lines.join("; ")))
        }
        Some(verb @ ("detach-sign" | "clearsign")) => {
            let file = asked.files.first();
            let data = read_input(file, stdin, place, &SIGN_INPUT)?;
            let certs = read_keyring(&place.home_of(&asked)).map_err(fail)?;
            let user = asked.local_user.as_deref();
            let (bytes, suffix) = if verb == "clearsign" {
                (clear_sign(&certs, user, &data).map_err(fail)?, "asc")
            } else {
                (detach_sign(&certs, user, &data, asked.armor).map_err(fail)?, if asked.armor { "asc" } else { "sig" })
            };
            let target = match (&asked.output, file) {
                (Some(out), _) => out.clone(),
                (None, Some(f)) if f != "-" => format!("{f}.{suffix}"),
                _ => "-".to_string(),
            };
            write_output(&target, &bytes, asked.yes, place)?;
            Ok(String::new())
        }
        Some("export") => {
            let certs = read_keyring(&place.home_of(&asked)).map_err(fail)?;
            let bytes = export(&certs, &asked.files, asked.armor).map_err(fail)?;
            if bytes.is_empty() {
                return Err("gpg: no public key to export; import one with --import".to_string());
            }
            write_output(asked.output.as_deref().unwrap_or("-"), &bytes, asked.yes, place)?;
            Ok(String::new())
        }
        Some(other) => Err(format!("gpg: the verb {other} is not part of this tool")),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    match run(&args, &mut io::stdin()) {
        Ok(text) => {
            let verb_prints = args.iter().any(|a| a == "--version" || a == "--help" || a == "-h") || args.is_empty();
            if verb_prints {
                println!("{text}");
            } else if !text.is_empty() {
                eprintln!("{text}");
            }
            ExitCode::SUCCESS
        }
        Err(why) => {
            eprintln!("{why}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
#[path = "main_test.rs"]
mod tests;
