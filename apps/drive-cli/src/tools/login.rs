//! `login`, `logout` and `whoami`: the login of this computer without a browser.
//!
//! `login --from-link FILE` imports a link file (the endpoint, the bucket, and either the
//! credentials or the path of the file that holds them) and stores it with mode 0600 in the folder
//! of the user (`~/.config/azdrive`) or, with `--system`, of the computer (`/etc/azdrive`). The
//! public key to seal to is stored next to it. Every file this command writes carries the marker
//! `written_by: azdrive login`, so that `logout` removes these files and nothing else. Nothing
//! secret is taken from a flag.

use std::path::{Path, PathBuf};

use azul_storage::verbs;
use serde_json::{json, Value};

use super::{
    config,
    exit::{self, from_ops, Failure},
    keys::{self, WRITTEN_BY},
    perm::{self, OpenFile},
    session, timefmt, Ctx,
};
use crate::link::{DriveLink, MAX_FILE_BYTES};

/// The marker line of the config file this command writes.
pub static CONFIG_MARKER: &str = "# written by azdrive login";

fn need_root(failure: Failure, dir: &Path) -> Failure {
    if failure.exit == exit::IO && failure.message.contains("Permission denied") {
        return Failure::new(
            exit::DENIED,
            "need-root",
            format!(
                "login: {} cannot be written by this user. --system needs root; without it the login is stored for this user",
                dir.display()
            ),
        );
    }
    failure
}

fn marked(bytes: &[u8]) -> bool {
    serde_json::from_slice::<Value>(bytes)
        .ok()
        .and_then(|v| v.get("written_by").and_then(Value::as_str).map(|s| s == WRITTEN_BY))
        .unwrap_or(false)
}

/// The lines of the config file for a login: what goes in front of every remote name, and the folder
/// of the backups when it is not `backups`. A key that is held to a folder (`held`, as the link says)
/// decides both: `backups/web1/` is the folder of the backups, any other folder goes in front of
/// every name. `asked` is the user's own `--prefix`.
///
/// # Errors
///
/// A failure (64) for a prefix outside the folder of the key: the drive would refuse every backup.
pub(crate) fn place_lines(held: &str, asked: &str) -> Result<Vec<(&'static str, String)>, Failure> {
    let held = match held.trim_matches('/') {
        "" => String::new(),
        folder => format!("{folder}/"),
    };
    if !asked.is_empty() {
        if !asked.starts_with(&held) {
            return Err(Failure::usage(format!(
                "login: this key works only below {held}. Leave --prefix out, or name a folder in it"
            )));
        }
        return Ok(vec![("AZDRIVE_PREFIX", asked.to_string())]);
    }
    Ok(match held.trim_end_matches('/') {
        "" | "backups" => Vec::new(),
        folder if folder.starts_with("backups/") => vec![("AZDRIVE_FOLDER", folder.to_string())],
        _ => vec![("AZDRIVE_PREFIX", held)],
    })
}

/// `azdrive login --from-link FILE`
///
/// # Errors
///
/// A failure with the exit status of its cause (see `azdrive help exit-codes`).
pub fn login(cx: &mut Ctx<'_, '_>) -> Result<(), Failure> {
    if !cx.parsed.positionals.is_empty() {
        return Err(Failure::usage("login: takes no names. Give --from-link FILE"));
    }
    let Some(from) = cx.parsed.value("from-link") else {
        return Err(Failure::usage(
            "login: --from-link FILE is needed. It is the link file the Workspace app wrote for this server, or one you made",
        ));
    };
    let from = Path::new(from);
    let given = OpenFile::open(from)?;
    let bytes = given.read(MAX_FILE_BYTES as u64)?;
    let mut value: Value = serde_json::from_slice(&bytes).map_err(|_| session::link_failure("link-bad:json", from))?;
    let Some(object) = value.as_object_mut() else {
        return Err(session::link_failure("link-bad:json", from));
    };
    if object.contains_key("credentials") {
        given.check_private("it holds the credentials")?;
    }
    if let Some(file) = cx.parsed.value("credentials") {
        let absolute = std::fs::canonicalize(file).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                Failure::new(exit::REFUSED, "file-missing", format!("login: {file} is not there"))
            } else {
                Failure::io(&format!("login: {file}"), &e)
            }
        })?;
        OpenFile::open(&absolute)?.check_private("it holds the credentials")?;
        object.insert("credentials_file".to_string(), Value::String(absolute.display().to_string()));
        object.remove("credentials");
    }
    object.insert("written_by".to_string(), Value::String(WRITTEN_BY.to_string()));
    let link_text = serde_json::to_string_pretty(&value)
        .map(|text| format!("{text}\n"))
        .map_err(|e| Failure::new(exit::FAILED, "json", format!("login: the link cannot be written: {e}")))?;
    let link = DriveLink::parse(link_text.as_bytes()).map_err(|code| session::link_failure(&code, from))?;
    if cx.settings.system {
        // Before the first file goes into it: the one that is made here is closed to the other users, and what is made in it is so too.
        perm::make_the_computers_dir(&cx.settings.config_dir)?;
        if let Some(file) = &link.credentials_file {
            let file = OpenFile::open(Path::new(file)).map_err(|_| session::link_failure("credentials-missing", from))?;
            file.check_credentials_of_the_computer(&cx.settings.config_dir)?;
        }
    }
    let now = cx.parts.clock.now();
    let (credentials, expires) = session::credentials(&link, from, now)?;

    let recipient = match cx.parsed.value("recipient").map(PathBuf::from).or_else(|| cx.settings.recipient.clone()) {
        Some(path) => Some(keys::load_recipient(&path)?),
        None => None,
    };
    let dir = cx.settings.config_dir.clone();
    let config_path = dir.join("config");
    // Its lines go on into the new one. One that is there and cannot be read stops the login, which would write over it.
    let existing = match config::open_file(&cx.settings.vars, &config_path).and_then(|file| file.read(config::MAX_CONFIG_BYTES)) {
        Ok(bytes) => Some(String::from_utf8_lossy(&bytes).into_owned()),
        Err(why) if why.code == "file-missing" => None,
        Err(why) => return Err(need_root(why, &dir)),
    };
    let ours = existing.as_ref().is_some_and(|text| text.starts_with(CONFIG_MARKER));
    // a prefix that an earlier login wrote was for the earlier link
    let asked = if link.prefix.is_empty() || !ours || cx.parsed.value("prefix").is_some() {
        cx.settings.prefix.clone()
    } else {
        String::new()
    };
    if asked.chars().any(|c| c.is_control() || c == '=') {
        return Err(Failure::usage("login: the prefix holds no control characters and no ="));
    }
    let lines = place_lines(&link.prefix, &asked)?;
    // what the check lists: a key that is held to a folder may look nowhere else
    let look = lines.iter().map(|(_, value)| format!("{}/", value.trim_end_matches('/'))).next().unwrap_or_default();

    // a key that only adds may ask the drive nothing, and a file to try it with could not be
    // deleted again: the first backup is the check
    let check = !cx.parsed.has("no-check") && !link.only_adds();
    if check {
        let resume = cx.settings.state_dir.join("resume");
        let handle = cx
            .parts
            .opener
            .open(&link, credentials, &resume)
            .map_err(|code| session::link_failure(&code, from))?;
        verbs::list(handle.drive(), &look, false, 1).map_err(|e| from_ops(&e, "login"))?;
    }

    let link_path = dir.join("link.json");
    let recipient_path = dir.join("recipient.pub");
    let guard = |failure: Failure| need_root(failure, &dir);
    let wanted: Vec<String> = lines.iter().map(|(name, value)| format!("{name}={value}")).collect();
    if !wanted.is_empty() && existing.is_some() && !ours {
        return Err(Failure::new(
            exit::CANNOT_CREATE,
            "exists",
            format!(
                "login: {} is there and was not written by azdrive login. Add {} to it by hand",
                config_path.display(),
                wanted.join(" and ")
            ),
        ));
    }
    perm::write_file(&link_path, link_text.as_bytes(), 0o600, true).map_err(guard)?;
    if let Some(public) = &recipient {
        let text = keys::public_file_text(public)?;
        perm::write_file(&recipient_path, text.as_bytes(), 0o644, true).map_err(guard)?;
    }
    // the place of the login before this one goes, what the user wrote below it stays
    let kept: Vec<&str> = existing.as_deref().filter(|_| ours).map_or_else(Vec::new, |text| {
        let place = |line: &str| {
            let name = line.split('=').next().unwrap_or_default().trim();
            matches!(name, "AZDRIVE_PREFIX" | "AZDRIVE_FOLDER")
        };
        text.lines().skip(1).filter(|line| !line.trim().is_empty() && !place(line)).collect()
    });
    if !wanted.is_empty() || !kept.is_empty() {
        let lines: Vec<&str> = wanted.iter().map(String::as_str).chain(kept).collect();
        let text = format!("{CONFIG_MARKER}\n{}\n", lines.join("\n"));
        // the address to ping is a secret, and a file that others may read is refused for it
        let mode = if text.contains("AZDRIVE_PING_URL") { 0o600 } else { 0o644 };
        perm::write_file(&config_path, text.as_bytes(), mode, true).map_err(guard)?;
    } else if ours {
        std::fs::remove_file(&config_path).map_err(|e| Failure::io(&config_path.display().to_string(), &e))?;
    }

    if cx.settings.json {
        return cx.print_json(&json!({
            "ok": true,
            "command": "login",
            "link_file": link_path.display().to_string(),
            "recipient_file": recipient.as_ref().map(|_| recipient_path.display().to_string()),
            "key_id": recipient.as_ref().map(azlin_drop::DropPublic::key_id_hex),
            "drive": link.drive,
            "endpoint": link.endpoint,
            "bucket": link.bucket,
            "expires": expires,
            "checked": check,
            "folder": link.prefix,
            "rights": link.rights,
        }));
    }
    cx.note(&format!(
        "login: stored {} (mode 0600) for {}/{}",
        link_path.display(),
        link.endpoint,
        link.bucket
    ));
    match &recipient {
        Some(public) => cx.note(&format!("login: backups are sealed to key {}", public.key_id_hex())),
        None => cx.note("login: no public key stored. Give --recipient FILE to put and backup, or use --plain"),
    }
    if let Some(at) = expires {
        cx.note(&format!("login: the credential ends {} UTC", timefmt::utc(at)));
    }
    cx.note(if check {
        "login: the storage answered"
    } else if link.only_adds() {
        "login: this key only adds backups. Make one now to see that it works"
    } else {
        "login: the storage was not asked (--no-check)"
    });
    Ok(())
}

/// `azdrive logout`
///
/// # Errors
///
/// A failure (2) for a file that is there and was not written by `login`; it stays.
pub fn logout(cx: &mut Ctx<'_, '_>) -> Result<(), Failure> {
    if !cx.parsed.positionals.is_empty() {
        return Err(Failure::usage("logout: takes no names"));
    }
    let dir = cx.settings.config_dir.clone();
    let mut removed = Vec::new();
    let mut left = Vec::new();
    for name in ["link.json", "recipient.pub", "config"] {
        let path = dir.join(name);
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let ours = if name == "config" {
            String::from_utf8_lossy(&bytes).starts_with(CONFIG_MARKER)
        } else {
            marked(&bytes)
        };
        if !ours {
            left.push(path);
            continue;
        }
        std::fs::remove_file(&path).map_err(|e| Failure::io(&path.display().to_string(), &e))?;
        removed.push(path);
    }
    if cx.settings.json {
        cx.print_json(&json!({
            "ok": left.is_empty(),
            "command": "logout",
            "removed": removed.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
            "left": left.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
        }))?;
    } else if removed.is_empty() && left.is_empty() {
        cx.note(&format!("logout: no login is stored in {}", dir.display()));
    } else {
        for path in &removed {
            cx.note(&format!("logout: removed {}", path.display()));
        }
    }
    if let Some(path) = left.first() {
        return Err(Failure::new(
            exit::REFUSED,
            "not-ours",
            format!("logout: {} was not written by azdrive login. It stays. Remove it by hand", path.display()),
        ));
    }
    Ok(())
}

/// `azdrive whoami`
///
/// # Errors
///
/// A failure (78) when there is no login or it is not usable.
pub fn whoami(cx: &mut Ctx<'_, '_>) -> Result<(), Failure> {
    if !cx.parsed.positionals.is_empty() {
        return Err(Failure::usage("whoami: takes no names"));
    }
    let link_path = session::find_link(cx.settings)?;
    let link = session::read_link(cx.settings, &link_path)?;
    let now = cx.parts.clock.now();
    let (_, expires) = session::credentials(&link, &link_path, now)?;
    let source = match &link.credentials_file {
        Some(file) => format!("file {file}"),
        None => "inside the link file".to_string(),
    };
    let recipient = keys::recipient(cx.settings).ok();
    let secret = cx.settings.secret_file.as_ref().map(|path| {
        let id = keys::load_secret(path)
            .ok()
            .and_then(|secret| secret.public().ok())
            .map(|public| public.key_id_hex());
        (path.clone(), id)
    });
    let key_id = recipient.as_ref().map(|(_, public)| public.key_id_hex());
    let matches = match (&key_id, secret.as_ref().and_then(|(_, id)| id.as_ref())) {
        (Some(public), Some(secret)) => Some(public == secret),
        _ => None,
    };
    if cx.settings.json {
        return cx.print_json(&json!({
            "ok": true,
            "command": "whoami",
            "link_file": link_path.display().to_string(),
            "drive": link.drive,
            "endpoint": link.endpoint,
            "region": link.region,
            "bucket": link.bucket,
            "credentials": source,
            "expires": expires,
            "recipient_file": recipient.as_ref().map(|(path, _)| path.display().to_string()),
            "recipient_key_id": key_id,
            "secret_file": secret.as_ref().map(|(path, _)| path.display().to_string()),
            "secret_key_id": secret.as_ref().and_then(|(_, id)| id.clone()),
            "keys_match": matches,
            "prefix": cx.settings.prefix,
            "config_file": cx.settings.config_file.as_ref().map(|p| p.display().to_string()),
            "state_dir": cx.settings.state_dir.display().to_string(),
        }));
    }
    let mut text = format!(
        "link file    {}\ndrive        {}{}\nbucket       {}\ncredentials  {source}\n",
        link_path.display(),
        link.endpoint,
        if link.drive.is_empty() { String::new() } else { format!(" ({})", link.drive) },
        link.bucket,
    );
    match expires {
        Some(at) => {
            let days = (at.saturating_sub(now)) / 86_400;
            text.push_str(&format!("expires      {} UTC (in {days} days)\n", timefmt::utc(at)));
        }
        None => text.push_str("expires      no end is set\n"),
    }
    match &recipient {
        Some((path, public)) => text.push_str(&format!(
            "seals to     key {} ({})\n",
            public.key_id_hex(),
            path.display()
        )),
        None => text.push_str("seals to     no public key is set (put and backup need --recipient or --plain)\n"),
    }
    match &secret {
        Some((path, Some(id))) => text.push_str(&format!("opens with   key {id} ({})\n", path.display())),
        Some((path, None)) => text.push_str(&format!("opens with   {} cannot be read as a secret key\n", path.display())),
        None => text.push_str("opens with   no secret key is set (get and restore need --secret-file)\n"),
    }
    if matches == Some(false) {
        text.push_str("warning      the secret key does not belong to the public key\n");
    }
    if !cx.settings.prefix.is_empty() {
        text.push_str(&format!("prefix       {}\n", cx.settings.prefix));
    }
    cx.print(&text)
}
