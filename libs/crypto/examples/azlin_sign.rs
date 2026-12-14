//! The signer of the install manifest, for the person who holds the release key.
//!
//! ```text
//! azlin_sign keygen SECRET_FILE PUBLIC_HEX_FILE   makes a key pair under suite 3 (Ed25519 and ML-DSA-87)
//! azlin_sign sign SECRET_FILE FILE SIGNATURE_FILE  signs FILE; azlin_verify checks the result
//! ```
//!
//! `keygen` looks at both paths first and makes nothing when either exists, so a key or a file is never
//! overwritten and no secret is left behind. The secret file is made readable by its owner only (Unix)
//! and is never printed. The public key is written as 5,248 hex digits: the text that goes into the
//! install script. `sign` writes the binary signature set of `azul_crypto::sig::sign`, which is
//! 4,765 bytes under suite 3.
//!
//! `sign` takes the secret key from the file named by its argument, never from the command line text.
//! On Unix it refuses a secret file that group or others can read (the way ssh does) and says to run
//! `chmod 600 FILE`; Windows has no such mode to check.
//!
//! The release key is the owner's. A test run makes its own key and throws it away; the key of a
//! test is never the key of a release. Random bytes come from the operating system. No primitive is
//! named here: the calls are `sig_keygen` and `sign` of azlin-crypto.

use std::io::{Read, Write};
use std::process::ExitCode;

use azul_crypto::registry::SUITE_STRONG_1024;
use azul_crypto::rng::OsRng;
use azul_crypto::sig::{sig_keygen, sign, SigningKeys};
use azul_crypto::Policy;

/// The domain that a signature binds the message to. `azlin_verify` checks the same text.
const DOMAIN: &str = "azlin-install-manifest v1";

/// A manifest is a few lines; a larger file is not one.
const MAX_FILE: u64 = 1 << 20;

/// The secret key of suite 3 is a few kilobytes; a larger file is not one.
const MAX_SECRET_FILE: u64 = 1 << 16;

fn main() -> ExitCode {
    match run() {
        Ok(line) => {
            println!("{line}");
            ExitCode::SUCCESS
        }
        Err(text) => {
            eprintln!("azlin_sign: {text}");
            ExitCode::from(2)
        }
    }
}

fn read_capped(path: &str, max: u64) -> Result<Vec<u8>, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("{path}: {e}"))?;
    if meta.len() > max {
        return Err(format!("{path}: {} bytes, the limit is {max}", meta.len()));
    }
    std::fs::read(path).map_err(|e| format!("{path}: {e}"))
}

/// The secret key file: opened once and checked on that open file (a regular file, on Unix not
/// readable by group or others), then read up to the cap.
fn read_secret(path: &str) -> Result<Vec<u8>, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("{path}: {e}"))?;
    let meta = file.metadata().map_err(|e| format!("{path}: {e}"))?;
    if !meta.is_file() {
        return Err(format!("{path}: not a regular file"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = meta.permissions().mode() & 0o777;
        if mode & 0o077 != 0 {
            return Err(format!("{path}: the secret key file can be read by others (mode {mode:03o}); run: chmod 600 {path}"));
        }
    }
    let mut bytes = Vec::new();
    (&file).take(MAX_SECRET_FILE + 1).read_to_end(&mut bytes).map_err(|e| format!("{path}: {e}"))?;
    if bytes.len() as u64 > MAX_SECRET_FILE {
        return Err(format!("{path}: more than {MAX_SECRET_FILE} bytes, a suite 3 secret key is smaller"));
    }
    Ok(bytes)
}

/// A new file; an existing one is an error, so a key or a signature is never overwritten.
fn create_new(path: &str, secret: bool) -> Result<std::fs::File, String> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(if secret { 0o600 } else { 0o644 });
    }
    #[cfg(not(unix))]
    let _ = secret;
    options.open(path).map_err(|e| format!("{path}: {e}"))
}

/// A new file with its bytes. A file that could not be written in full is removed again.
fn write_new(path: &str, bytes: &[u8], secret: bool) -> Result<(), String> {
    let mut file = create_new(path, secret)?;
    if let Err(e) = file.write_all(bytes) {
        drop(file);
        let _ = std::fs::remove_file(path);
        return Err(format!("{path}: {e}"));
    }
    Ok(())
}

fn to_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn run() -> Result<String, String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<&str>>().as_slice() {
        ["keygen", secret_path, public_path] => {
            if secret_path == public_path {
                return Err("the secret file and the public file are the same file".to_string());
            }
            for path in [secret_path, public_path] {
                if std::fs::symlink_metadata(path).is_ok() {
                    return Err(format!("{path}: exists; azlin_sign never overwrites a file"));
                }
            }
            let (public, secret) = sig_keygen(SUITE_STRONG_1024, &mut OsRng).map_err(|e| format!("key generation failed: {e:?}"))?;
            write_new(secret_path, &secret.to_bytes(), true)?;
            let public_text = format!("{}\n", to_hex(&public.to_bytes()));
            if let Err(text) = write_new(public_path, public_text.as_bytes(), false) {
                let _ = std::fs::remove_file(secret_path);
                return Err(format!("{text}; the new secret key file was removed again"));
            }
            Ok(format!("made a key pair: suite 3, key {}", public.bundle_id().to_hex()))
        }
        ["sign", secret_path, file_path, signature_path] => {
            let secret = read_secret(secret_path)?;
            let keys = SigningKeys::from_bytes(SUITE_STRONG_1024, &secret).map_err(|e| format!("{secret_path} is not a suite 3 secret key: {e:?}"))?;
            let message = read_capped(file_path, MAX_FILE)?;
            let policy = Policy::strongest();
            let set = sign(&policy, &keys, DOMAIN, &message, &mut OsRng).map_err(|e| format!("signing failed: {e:?}"))?;
            write_new(signature_path, &set.to_bytes(), false)?;
            Ok(format!("signed {} bytes: suite 3, key {}", message.len(), keys.verify_keys().bundle_id().to_hex()))
        }
        _ => Err("usage: azlin_sign keygen SECRET_FILE PUBLIC_HEX_FILE | azlin_sign sign SECRET_FILE FILE SIGNATURE_FILE".to_string()),
    }
}
