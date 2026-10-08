//! The secrets repo (D26, D60): a private git repository (any remote, a local path or a USB stick) of
//! age-encrypted YAML files, one per concern and environment (`trial/hetzner.yaml.age`,
//! `live/cloudflare.yaml.age`, ...). Your age identity lives in the OS keychain with a printed backup;
//! `ctl` keeps a local clone and works from it when the remote is unreachable.
//!
//! Files are standard age files (the `age` CLI reads them with the same identity); `sops` is not
//! required (X16).

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use age::secrecy::ExposeSecret;

use super::config::{self, config_dir, CtlConfig};
use super::keychain;

pub const IDENTITY_SECRET: &str = "secrets/age-identity";

pub fn clone_dir(cfg: &CtlConfig) -> PathBuf {
    cfg.secrets
        .clone_dir
        .as_ref()
        .map(PathBuf::from)
        .unwrap_or_else(|| config_dir().join("secrets"))
}

fn identity() -> anyhow::Result<age::x25519::Identity> {
    let s = keychain::get(IDENTITY_SECRET).ok_or_else(|| {
        anyhow::anyhow!("no age identity in the keychain: run `azctl secrets init`")
    })?;
    s.trim()
        .parse::<age::x25519::Identity>()
        .map_err(|e| anyhow::anyhow!("age identity: {e}"))
}

fn recipients(repo: &Path) -> anyhow::Result<Vec<age::x25519::Recipient>> {
    let text = std::fs::read_to_string(repo.join(".age-recipients"))
        .map_err(|_| anyhow::anyhow!("no .age-recipients in {}", repo.display()))?;
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| {
            l.parse::<age::x25519::Recipient>()
                .map_err(|e| anyhow::anyhow!("recipient {l}: {e}"))
        })
        .collect()
}

pub fn encrypt(repo: &Path, plain: &[u8]) -> anyhow::Result<Vec<u8>> {
    let rs = recipients(repo)?;
    anyhow::ensure!(!rs.is_empty(), "no recipients");
    let enc = age::Encryptor::with_recipients(rs.iter().map(|r| r as &dyn age::Recipient))
        .map_err(|e| anyhow::anyhow!("age: {e}"))?;
    let mut out = Vec::new();
    let armored = age::armor::ArmoredWriter::wrap_output(&mut out, age::armor::Format::AsciiArmor)?;
    let mut w = enc.wrap_output(armored)?;
    w.write_all(plain)?;
    w.finish().and_then(|a| a.finish())?;
    Ok(out)
}

pub fn decrypt(data: &[u8]) -> anyhow::Result<Vec<u8>> {
    let id = identity()?;
    let armored = age::armor::ArmoredReader::new(data);
    let dec = age::Decryptor::new(armored).map_err(|e| anyhow::anyhow!("age: {e}"))?;
    let mut r = dec
        .decrypt(std::iter::once(&id as &dyn age::Identity))
        .map_err(|e| anyhow::anyhow!("age: {e} (is this file encrypted to your identity?)"))?;
    let mut out = Vec::new();
    r.read_to_end(&mut out)?;
    Ok(out)
}

fn git(repo: &Path, args: &[&str]) -> anyhow::Result<String> {
    let out = Command::new("git").args(args).current_dir(repo).output()?;
    anyhow::ensure!(
        out.status.success(),
        "git {}: {}",
        args.join(" "),
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

/// The local clone, cloning or pulling first when a remote is configured (failures are tolerated: D60).
pub fn repo(cfg: &CtlConfig, sync: bool) -> anyhow::Result<PathBuf> {
    let dir = clone_dir(cfg);
    if !dir.join(".git").exists() {
        match cfg.secrets.repo.as_deref() {
            Some(remote) if !Path::new(remote).is_dir() || Path::new(remote).join("HEAD").exists() => {
                std::fs::create_dir_all(dir.parent().unwrap_or(&dir))?;
                let st = Command::new("git").args(["clone", "-q", remote]).arg(&dir).status()?;
                anyhow::ensure!(st.success(), "git clone {remote} failed (offline? `azctl secrets init --local` creates a repo without a remote)");
            }
            Some(local) => {
                // a local path or a USB stick: use it in place
                return Ok(PathBuf::from(local));
            }
            None => anyhow::bail!("no secrets repo: `azctl config set secrets.repo <git-url|path>` or `azctl secrets init --local`"),
        }
    } else if sync && cfg.secrets.repo.is_some() {
        if let Err(e) = git(&dir, &["pull", "-q", "--ff-only"]) {
            eprintln!("secrets: working from the local clone ({e})");
        }
    }
    Ok(dir)
}

fn commit_and_push(cfg: &CtlConfig, repo: &Path, msg: &str) -> anyhow::Result<()> {
    git(repo, &["add", "-A"])?;
    let status = git(repo, &["status", "--porcelain"])?;
    if status.trim().is_empty() {
        return Ok(());
    }
    git(
        repo,
        &[
            "-c",
            "user.name=azctl",
            "-c",
            "user.email=azctl@localhost",
            "commit",
            "-q",
            "-m",
            msg,
        ],
    )?;
    if cfg.secrets.repo.is_some()
        && git(repo, &["remote"])
            .map(|r| !r.trim().is_empty())
            .unwrap_or(false)
    {
        if let Err(e) = git(repo, &["push", "-q"]) {
            eprintln!("secrets: committed locally; push later ({e})");
        }
    }
    Ok(())
}

/// `azctl secrets init [--local]`: the age identity (keychain + printed backup), the repo layout.
pub fn init(cfg: &mut CtlConfig, local: bool) -> anyhow::Result<()> {
    let id = match keychain::get(IDENTITY_SECRET) {
        Some(s) => {
            println!(
                "age identity already in the keychain (public key {})",
                s.trim()
                    .parse::<age::x25519::Identity>()
                    .map(|i| i.to_public().to_string())
                    .unwrap_or_default()
            );
            s.trim()
                .parse::<age::x25519::Identity>()
                .map_err(|e| anyhow::anyhow!("{e}"))?
        }
        None => {
            let id = age::x25519::Identity::generate();
            keychain::set(IDENTITY_SECRET, id.to_string().expose_secret())
                .map_err(|e| anyhow::anyhow!("keychain: {e}"))?;
            println!("new age identity stored in the keychain.\n\nPRINTED BACKUP (the emergency kit of §18.8; keep it on paper, not in the repo):\n\n  {}\n", id.to_string().expose_secret());
            id
        }
    };
    let dir = clone_dir(cfg);
    if local && cfg.secrets.repo.is_none() {
        std::fs::create_dir_all(&dir)?;
        if !dir.join(".git").exists() {
            let st = Command::new("git")
                .args(["init", "-q"])
                .arg(&dir)
                .status()?;
            anyhow::ensure!(st.success(), "git init");
        }
    }
    let repo = repo(cfg, false)?;
    for sub in ["trial", "live"] {
        std::fs::create_dir_all(repo.join(sub))?;
    }
    let rec = repo.join(".age-recipients");
    let pubkey = id.to_public().to_string();
    let existing = std::fs::read_to_string(&rec).unwrap_or_default();
    if !existing.lines().any(|l| l.trim() == pubkey) {
        std::fs::write(&rec, format!("{existing}{pubkey}\n"))?;
    }
    if !repo.join("README.md").exists() {
        std::fs::write(repo.join("README.md"), "# azlin secrets\n\nage-encrypted YAML per environment (`trial/`, `live/`), edited with `azctl secrets edit`.\nRecipients: `.age-recipients`. Files: hetzner.yaml, cloudflare.yaml, token-server.yaml, discord.yaml, release.yaml.\n")?;
    }
    for (sub, name, template) in [
        ("trial", "hetzner.yaml", "robot_user: \"\"\nrobot_password: \"\"\ncloud_token: \"\"\ndns_token: \"\"\n"),
        ("trial", "cloudflare.yaml", "token: \"\"\naccount_id: \"\"\nzone_id: \"\"\nfailover_zone_id: \"\"\n"),
        ("trial", "token-server.yaml", "token_master: \"\"\ncontrol_token: \"\"\n"),
        ("trial", "discord.yaml", "webhook: \"\"\n"),
        ("trial", "release.yaml", "r2_access_key: \"\"\nr2_secret_key: \"\"\nr2_endpoint: \"\"\nsigning_key: \"\"   # the CI key's copy for `release sign --offline` (D60)\n"),
    ] {
        let p = repo.join(sub).join(format!("{name}.age"));
        if !p.exists() {
            std::fs::write(&p, encrypt(&repo, template.as_bytes())?)?;
        }
    }
    commit_and_push(cfg, &repo, "secrets: init")?;
    println!("secrets repo at {} (recipient {pubkey})", repo.display());
    Ok(())
}

fn file_path(repo: &Path, name: &str) -> PathBuf {
    let name = name.trim_end_matches(".age");
    repo.join(format!("{name}.age"))
}

/// A YAML value by path: `trial/cloudflare.token` -> file `trial/cloudflare.yaml.age`, key `token`.
pub fn get(cfg: &CtlConfig, path: &str) -> anyhow::Result<String> {
    let repo = repo(cfg, false)?;
    let (file, key) = path
        .rsplit_once('.')
        .ok_or_else(|| anyhow::anyhow!("secret paths look like trial/cloudflare.token"))?;
    let data = std::fs::read(file_path(&repo, &format!("{file}.yaml")))
        .map_err(|e| anyhow::anyhow!("{file}.yaml.age: {e}"))?;
    let plain = decrypt(&data)?;
    yaml_get(&String::from_utf8_lossy(&plain), key)
        .ok_or_else(|| anyhow::anyhow!("no `{key}` in {file}.yaml"))
}

pub fn yaml_get(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|l| {
        let l = l.split('#').next().unwrap_or("").trim();
        let (k, v) = l.split_once(':')?;
        (k.trim() == key).then(|| v.trim().trim_matches('"').trim_matches('\'').to_string())
    })
}

pub fn yaml_set(text: &str, key: &str, value: &str) -> String {
    let mut found = false;
    let mut out: Vec<String> = text
        .lines()
        .map(|l| {
            let k = l.split(':').next().unwrap_or("").trim();
            if k == key {
                found = true;
                format!("{key}: \"{value}\"")
            } else {
                l.to_string()
            }
        })
        .collect();
    if !found {
        out.push(format!("{key}: \"{value}\""));
    }
    out.join("\n") + "\n"
}

pub fn set(cfg: &CtlConfig, path: &str, value: &str) -> anyhow::Result<()> {
    let repo = repo(cfg, true)?;
    let (file, key) = path
        .rsplit_once('.')
        .ok_or_else(|| anyhow::anyhow!("secret paths look like trial/cloudflare.token"))?;
    let p = file_path(&repo, &format!("{file}.yaml"));
    let plain = if p.exists() {
        String::from_utf8_lossy(&decrypt(&std::fs::read(&p)?)?).to_string()
    } else {
        String::new()
    };
    std::fs::write(&p, encrypt(&repo, yaml_set(&plain, key, value).as_bytes())?)?;
    commit_and_push(cfg, &repo, &format!("secrets: set {path}"))
}

/// `azctl secrets edit trial/payment.yaml`: decrypt into a private temp file for `$EDITOR`, re-encrypt
/// on exit, shred the temp file.
pub fn edit(cfg: &CtlConfig, file: &str) -> anyhow::Result<()> {
    let repo = repo(cfg, true)?;
    let p = file_path(&repo, file);
    let plain = if p.exists() {
        decrypt(&std::fs::read(&p)?)?
    } else {
        Vec::new()
    };
    let tmp = tempfile::Builder::new()
        .prefix(".azlin-secret-")
        .suffix(".yaml")
        .tempfile_in(std::env::temp_dir())?;
    #[cfg(unix)]
    std::fs::set_permissions(
        tmp.path(),
        std::os::unix::fs::PermissionsExt::from_mode(0o600),
    )?;
    std::fs::write(tmp.path(), &plain)?;
    let editor = std::env::var("EDITOR").unwrap_or_else(|_| "vi".into());
    let st = Command::new("sh")
        .arg("-c")
        .arg(format!("{editor} \"$1\""))
        .arg("sh")
        .arg(tmp.path())
        .status()?;
    let edited = std::fs::read(tmp.path())?;
    // overwrite before unlinking
    std::fs::write(tmp.path(), vec![0u8; edited.len()])?;
    drop(tmp);
    anyhow::ensure!(st.success(), "editor exited with {st}");
    if edited == plain {
        println!("unchanged");
        return Ok(());
    }
    std::fs::write(&p, encrypt(&repo, &edited)?)?;
    commit_and_push(cfg, &repo, &format!("secrets: edit {file}"))
}

pub fn add_recipient(cfg: &CtlConfig, pubkey: &str) -> anyhow::Result<()> {
    let repo = repo(cfg, true)?;
    pubkey
        .parse::<age::x25519::Recipient>()
        .map_err(|e| anyhow::anyhow!("not an age public key: {e}"))?;
    let rec = repo.join(".age-recipients");
    let existing = std::fs::read_to_string(&rec).unwrap_or_default();
    if !existing.lines().any(|l| l.trim() == pubkey) {
        std::fs::write(&rec, format!("{existing}{pubkey}\n"))?;
    }
    // re-encrypt everything for the new set
    let mut n = 0;
    for entry in walk(&repo) {
        let plain = decrypt(&std::fs::read(&entry)?)?;
        std::fs::write(&entry, encrypt(&repo, &plain)?)?;
        n += 1;
    }
    commit_and_push(
        cfg,
        &repo,
        &format!("secrets: add recipient ({n} files re-encrypted)"),
    )?;
    println!("{n} files re-encrypted for {pubkey}");
    Ok(())
}

fn walk(repo: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for sub in ["trial", "live"] {
        if let Ok(rd) = std::fs::read_dir(repo.join(sub)) {
            out.extend(
                rd.flatten()
                    .map(|e| e.path())
                    .filter(|p| p.extension().map(|x| x == "age").unwrap_or(false)),
            );
        }
    }
    out.sort();
    out
}

pub fn list(cfg: &CtlConfig) -> anyhow::Result<()> {
    let repo = repo(cfg, false)?;
    for p in walk(&repo) {
        println!("{}", p.strip_prefix(&repo).unwrap_or(&p).display());
    }
    Ok(())
}

/// `azctl secrets push token-server --env live`: the Worker's secrets through `wrangler secret put`.
/// Nothing talks to Cloudflare from here; wrangler does, with the operator's login (`--dry-run` prints).
pub fn push_token_server(cfg: &CtlConfig, env: &str, dry_run: bool) -> anyhow::Result<()> {
    let repo = repo(cfg, true)?;
    let plain = String::from_utf8_lossy(&decrypt(&std::fs::read(file_path(
        &repo,
        &format!("{env}/token-server.yaml"),
    ))?)?)
    .to_string();
    let workers = token_worker_dir(&super::build::iso_dir()?);
    for (key, var) in [
        ("token_master", "TOKEN_MASTER"),
        ("control_token", "CONTROL_TOKEN"),
        ("control_url", "CONTROL_URL"),
        ("issuer_keys", "ISSUER_KEYS"),
    ] {
        let Some(v) = yaml_get(&plain, key).filter(|v| !v.is_empty()) else {
            println!("{var}: not set in {env}/token-server.yaml (skipped)");
            continue;
        };
        if dry_run {
            println!(
                "wrangler secret put {var} --env {env}   ({} bytes)",
                v.len()
            );
            continue;
        }
        let mut c = Command::new("npx")
            .args(["wrangler", "secret", "put", var, "--env", env])
            .current_dir(&workers)
            .stdin(std::process::Stdio::piped())
            .spawn()?;
        c.stdin.take().expect("stdin").write_all(v.as_bytes())?;
        anyhow::ensure!(c.wait()?.success(), "wrangler secret put {var} failed");
        println!("{var}: installed");
    }
    Ok(())
}

/// The token server Worker's folder under `iso/`: `wrangler secret put` runs there, next to its
/// `wrangler.toml`.
fn token_worker_dir(iso: &Path) -> PathBuf {
    iso.join("azworker").join("token")
}

/// `azctl secrets rotate <name>`: a new value for what `ctl` can mint itself (the token master, a node's
/// admin token); provider keys are rotated at the provider and then stored with `secrets set`.
pub async fn rotate(cfg: &CtlConfig, env: &str, name: &str, yes: bool) -> anyhow::Result<()> {
    match name {
        "token-master" => {
            anyhow::ensure!(config::confirm(&format!("rotate the token master of {env}? Nodes keep the previous epochs; the token server must get the new value (`secrets push token-server`)"), yes)?, "cancelled");
            let master = azlin_proto::random_vec(32);
            let b64 = azlin_proto::b64(&master);
            keychain::set(&config::secret_name(env, "token-master"), &b64).map_err(|e| anyhow::anyhow!("keychain: {e}"))?;
            set(cfg, &format!("{env}/token-server.token_master"), &b64)?;
            let ctl = super::control::Ctl::connect(cfg, env)?;
            let m: [u8; 32] = master.as_slice().try_into().expect("32");
            for b in ctl.blocks().await? {
                let epochs = ctl.block_secrets_rotate(&b, &m).await?;
                println!("block {}: sealed epochs {epochs:?}", b.name);
            }
            ctl.rollout_log("ctl", "secrets-rotate", Some("token-master")).await?;
            Ok(())
        }
        other => anyhow::bail!("{other}: rotate it at the provider, then `azctl secrets set {env}/<file>.<key> <value>`"),
    }
}

/// A provider secret for `ctl` commands: the secrets repo first, then `AZLIN_SECRET_<ENV>_<FILE>_<KEY>`.
pub fn provider(cfg: &CtlConfig, env: &str, file: &str, key: &str) -> Option<String> {
    let var = format!(
        "AZLIN_SECRET_{}_{}_{}",
        env.to_ascii_uppercase(),
        file.to_ascii_uppercase().replace('-', "_"),
        key.to_ascii_uppercase()
    );
    if let Ok(v) = std::env::var(&var) {
        return Some(v);
    }
    get(cfg, &format!("{env}/{file}.{key}"))
        .ok()
        .filter(|v| !v.is_empty())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    /// The `[vars]` names of a Worker's wrangler.toml, and each `[env.<name>]`'s.
    fn worker_vars(worker: &str) -> (BTreeSet<String>, Vec<(String, BTreeSet<String>)>) {
        let iso = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
        let path = iso.join("azworker").join(worker).join("wrangler.toml");
        let text = std::fs::read_to_string(&path).expect("wrangler.toml");
        let doc: toml::Table = toml::from_str(&text).expect("TOML");
        let names = |v: Option<&toml::Value>| -> BTreeSet<String> {
            v.and_then(toml::Value::as_table)
                .map(|t| t.keys().cloned().collect())
                .unwrap_or_default()
        };
        let envs: Vec<(String, BTreeSet<String>)> = doc
            .get("env")
            .and_then(toml::Value::as_table)
            .map(|t| {
                t.iter()
                    .map(|(name, env)| (name.clone(), names(env.get("vars"))))
                    .collect()
            })
            .unwrap_or_default();
        (names(doc.get("vars")), envs)
    }

    #[test]
    fn every_environment_of_the_workers_names_every_var_since_wrangler_does_not_inherit_them() {
        for worker in ["token", "watcher"] {
            let (top, envs) = worker_vars(worker);
            assert!(!top.is_empty(), "{worker}: no [vars]");
            assert!(!envs.is_empty(), "{worker}: no [env.*]");
            for (name, vars) in envs {
                assert_eq!(vars, top, "{worker}: the vars of [env.{name}]");
            }
        }
    }

    #[test]
    fn the_token_server_secrets_are_pushed_from_the_folder_that_holds_the_workers_wrangler_toml() {
        let iso = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
        let dir = token_worker_dir(&iso);
        assert!(
            dir.join("wrangler.toml").is_file(),
            "no wrangler.toml in {}",
            dir.display()
        );
    }
}
