//! Secrets for `ctl` live in the OS keychain (D20-style: never plaintext on disk): the macOS Keychain
//! (`security`), the freedesktop Secret Service (`secret-tool`) on Linux, the Credential Manager on
//! Windows. Environment variables override for CI (`AZLIN_SECRET_<NAME>`). Where no keychain exists
//! (containers, the cloud sandbox) an encrypted file (argon2id + XSalsa20-Poly1305) with a passphrase
//! from `AZLIN_KEYCHAIN_PASSPHRASE` stands in, and `ctl` says so.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

const SERVICE: &str = "io.azlin.ctl";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    MacOs,
    SecretTool,
    Windows,
    File,
}

pub fn backend() -> Backend {
    if let Ok(b) = std::env::var("AZLIN_KEYCHAIN") {
        return match b.as_str() {
            "macos" => Backend::MacOs,
            "secret-tool" => Backend::SecretTool,
            "windows" => Backend::Windows,
            _ => Backend::File,
        };
    }
    if cfg!(target_os = "macos") {
        Backend::MacOs
    } else if cfg!(target_os = "windows") {
        Backend::Windows
    } else if which("secret-tool") && std::env::var("DBUS_SESSION_BUS_ADDRESS").is_ok() {
        Backend::SecretTool
    } else {
        Backend::File
    }
}

pub fn describe() -> String {
    match backend() {
        Backend::MacOs => "macOS Keychain".into(),
        Backend::SecretTool => "Secret Service (secret-tool)".into(),
        Backend::Windows => "Windows Credential Manager".into(),
        Backend::File => format!(
            "encrypted file {} (no OS keychain found; passphrase from AZLIN_KEYCHAIN_PASSPHRASE)",
            file_path().display()
        ),
    }
}

fn which(bin: &str) -> bool {
    std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).any(|d| d.join(bin).is_file()))
        .unwrap_or(false)
}

fn env_name(name: &str) -> String {
    format!(
        "AZLIN_SECRET_{}",
        name.to_ascii_uppercase().replace(['/', '-', '.'], "_")
    )
}

pub fn get(name: &str) -> Option<String> {
    if let Ok(v) = std::env::var(env_name(name)) {
        return Some(v);
    }
    match backend() {
        Backend::MacOs => run(Command::new("security").args(["find-generic-password", "-a", SERVICE, "-s", name, "-w"]), None),
        Backend::SecretTool => run(Command::new("secret-tool").args(["lookup", "service", SERVICE, "key", name]), None),
        Backend::Windows => run(
            Command::new("powershell").args(["-NoProfile", "-Command", &format!(
                "[void][Windows.Security.Credentials.PasswordVault,Windows.Security.Credentials,ContentType=WindowsRuntime];$v=New-Object Windows.Security.Credentials.PasswordVault;$c=$v.Retrieve('{SERVICE}','{name}');$c.RetrievePassword();$c.Password"
            )]),
            None,
        ),
        Backend::File => file::get(name),
    }
    .map(|s| s.trim_end_matches(['\r', '\n']).to_string())
    .filter(|s| !s.is_empty())
}

pub fn set(name: &str, value: &str) -> Result<(), String> {
    match backend() {
        Backend::MacOs => run(Command::new("security").args(["add-generic-password", "-U", "-a", SERVICE, "-s", name, "-w", value]), None).map(|_| ()).ok_or("security failed".into()),
        Backend::SecretTool => run(Command::new("secret-tool").args(["store", "--label", &format!("azlin ctl: {name}"), "service", SERVICE, "key", name]), Some(value)).map(|_| ()).ok_or("secret-tool failed".into()),
        Backend::Windows => run(
            Command::new("powershell").args(["-NoProfile", "-Command", &format!(
                "[void][Windows.Security.Credentials.PasswordVault,Windows.Security.Credentials,ContentType=WindowsRuntime];$v=New-Object Windows.Security.Credentials.PasswordVault;$v.Add((New-Object Windows.Security.Credentials.PasswordCredential('{SERVICE}','{name}','{}')))",
                value.replace('\'', "''")
            )]),
            None,
        )
        .map(|_| ())
        .ok_or("powershell failed".into()),
        Backend::File => file::set(name, value),
    }
}

/// Removes `name`; nothing happens when it is not there.
pub fn delete(name: &str) -> Result<(), String> {
    match backend() {
        Backend::MacOs => {
            let args = ["delete-generic-password", "-a", SERVICE, "-s", name];
            run(Command::new("security").args(args), None);
            Ok(())
        }
        Backend::SecretTool => {
            let args = ["clear", "service", SERVICE, "key", name];
            run(Command::new("secret-tool").args(args), None);
            Ok(())
        }
        Backend::Windows => {
            let script = format!(
                "[void][Windows.Security.Credentials.PasswordVault,Windows.Security.Credentials,ContentType=WindowsRuntime];$v=New-Object Windows.Security.Credentials.PasswordVault;try{{$v.Remove($v.Retrieve('{SERVICE}','{name}'))}}catch{{}}"
            );
            run(
                Command::new("powershell").args(["-NoProfile", "-Command", &script]),
                None,
            );
            Ok(())
        }
        Backend::File => file::delete(name),
    }
}

fn run(cmd: &mut Command, stdin: Option<&str>) -> Option<String> {
    cmd.stdin(if stdin.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::null());
    let mut child = cmd.spawn().ok()?;
    if let Some(input) = stdin {
        if let Some(mut si) = child.stdin.take() {
            let _ = si.write_all(input.as_bytes());
        }
    }
    let out = child.wait_with_output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).to_string())
}

pub fn file_path() -> PathBuf {
    super::config::config_dir().join("keychain.enc")
}

mod file {
    use std::collections::BTreeMap;

    use crypto_secretbox::aead::{Aead, KeyInit};
    use crypto_secretbox::XSalsa20Poly1305;

    fn passphrase() -> Result<String, String> {
        std::env::var("AZLIN_KEYCHAIN_PASSPHRASE").map_err(|_| "no OS keychain available: set AZLIN_KEYCHAIN_PASSPHRASE to use the encrypted file instead".to_string())
    }

    fn key(pass: &str, salt: &[u8]) -> [u8; 32] {
        let mut out = [0u8; 32];
        let params = argon2::Params::new(64 * 1024, 3, 1, Some(32)).expect("params");
        argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params)
            .hash_password_into(pass.as_bytes(), salt, &mut out)
            .expect("argon2");
        out
    }

    fn load() -> Result<(Vec<u8>, BTreeMap<String, String>), String> {
        let p = super::file_path();
        if !p.exists() {
            return Ok((azlin_proto::random_vec(16), BTreeMap::new()));
        }
        let raw = std::fs::read(&p).map_err(|e| e.to_string())?;
        if raw.len() < 16 + 24 {
            return Err("keychain file is corrupt".into());
        }
        let (salt, rest) = raw.split_at(16);
        let (nonce, ct) = rest.split_at(24);
        let cipher = XSalsa20Poly1305::new((&key(&passphrase()?, salt)).into());
        let pt = cipher
            .decrypt(nonce.into(), ct)
            .map_err(|_| "wrong passphrase for the keychain file".to_string())?;
        Ok((
            salt.to_vec(),
            serde_json::from_slice(&pt).map_err(|e| e.to_string())?,
        ))
    }

    fn save(salt: &[u8], map: &BTreeMap<String, String>) -> Result<(), String> {
        let cipher = XSalsa20Poly1305::new((&key(&passphrase()?, salt)).into());
        let nonce = azlin_proto::random_vec(24);
        let ct = cipher
            .encrypt(
                nonce.as_slice().into(),
                serde_json::to_vec(map)
                    .map_err(|e| e.to_string())?
                    .as_slice(),
            )
            .map_err(|e| e.to_string())?;
        let mut out = salt.to_vec();
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&ct);
        let p = super::file_path();
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        std::fs::write(&p, out).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600));
        }
        Ok(())
    }

    pub fn get(name: &str) -> Option<String> {
        load().ok().and_then(|(_, m)| m.get(name).cloned())
    }

    pub fn set(name: &str, value: &str) -> Result<(), String> {
        let (salt, mut m) = load()?;
        m.insert(name.to_string(), value.to_string());
        save(&salt, &m)
    }

    pub fn delete(name: &str) -> Result<(), String> {
        let (salt, mut m) = load()?;
        if m.remove(name).is_some() {
            save(&salt, &m)?;
        }
        Ok(())
    }
}
