//! The settings: flags, then the environment (`AZDRIVE_*`), then a config file, then the
//! defaults. The config file is `AZDRIVE_KEY=value` lines, so the same file is a systemd
//! `EnvironmentFile`. No variable and no key of the file holds a secret: keys and credentials
//! are files of their own, and a file that holds one must be mode 0600 ([`crate::tools::perm`]).

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use super::{
    args::Parsed,
    exit::Failure,
    perm::{self, OpenFile},
};

/// A snapshot of the environment: the variables this program reads.
pub type Vars = BTreeMap<String, String>;

/// The most bytes of a config file that are read.
pub const MAX_CONFIG_BYTES: u64 = 64 * 1024;

/// The variables a snapshot of the process environment keeps.
#[must_use]
pub fn wanted_var(name: &str) -> bool {
    name.starts_with("AZDRIVE_")
        || matches!(
            name,
            "HOME" | "XDG_CONFIG_HOME" | "XDG_STATE_HOME" | "APPDATA" | "LOCALAPPDATA" | "PROGRAMDATA" | "PATH" | "HOSTNAME" | "USER" | "USERNAME"
        )
}

/// The effective settings of one run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    /// The config file that was read, if any.
    pub config_file: Option<PathBuf>,
    /// The link file named by a flag, the environment or the config file.
    pub link: Option<PathBuf>,
    pub recipient: Option<PathBuf>,
    pub secret_file: Option<PathBuf>,
    /// The monitoring URL that backups ping. A secret: never shown.
    pub ping_url: Option<String>,
    /// Where backups write a Prometheus textfile.
    pub prom_dir: Option<PathBuf>,
    /// Put in front of every remote name; empty or ending in `/`.
    pub prefix: String,
    /// The folder of the backups; `None`: `backups`.
    pub folder: Option<String>,
    pub system: bool,
    pub config_dir: PathBuf,
    pub state_dir: PathBuf,
    pub json: bool,
    pub quiet: bool,
    /// Every key of the config file, for a command that reads more of them.
    pub file: Vars,
    /// The environment snapshot.
    pub vars: Vars,
}

fn var<'a>(vars: &'a Vars, name: &str) -> Option<&'a str> {
    vars.get(name).map(String::as_str).filter(|v| !v.is_empty())
}

/// The folder of the login files: `AZDRIVE_CONFIG_DIR`, else the user's, else (no home) the
/// computer's.
#[must_use]
pub fn config_dir(vars: &Vars, system: bool) -> PathBuf {
    if !system {
        if let Some(dir) = var(vars, "AZDRIVE_CONFIG_DIR") {
            return PathBuf::from(dir);
        }
        if cfg!(windows) {
            if let Some(dir) = var(vars, "APPDATA") {
                return Path::new(dir).join("azdrive");
            }
        } else if let Some(dir) = var(vars, "XDG_CONFIG_HOME") {
            return Path::new(dir).join("azdrive");
        } else if let Some(home) = var(vars, "HOME") {
            return Path::new(home).join(".config").join("azdrive");
        }
    }
    system_config_dir(vars)
}

/// The folder of the login files for every user of the computer.
#[must_use]
pub fn system_config_dir(vars: &Vars) -> PathBuf {
    if cfg!(windows) {
        let base = var(vars, "PROGRAMDATA").unwrap_or("C:\\ProgramData");
        Path::new(base).join("azdrive")
    } else {
        PathBuf::from("/etc/azdrive")
    }
}

/// Where unfinished uploads and job records are kept.
#[must_use]
pub fn state_dir(vars: &Vars, system: bool) -> PathBuf {
    if !system {
        if let Some(dir) = var(vars, "AZDRIVE_STATE_DIR") {
            return PathBuf::from(dir);
        }
        if cfg!(windows) {
            if let Some(dir) = var(vars, "LOCALAPPDATA") {
                return Path::new(dir).join("azdrive");
            }
        } else if let Some(dir) = var(vars, "XDG_STATE_HOME") {
            return Path::new(dir).join("azdrive");
        } else if let Some(home) = var(vars, "HOME") {
            return Path::new(home).join(".local").join("state").join("azdrive");
        }
    }
    if cfg!(windows) {
        system_config_dir(vars).join("state")
    } else {
        PathBuf::from("/var/lib/azdrive")
    }
}

/// The lines `KEY=value` of a config file. A comment starts with `#`. `export ` in front and
/// one pair of quotes around the value are allowed. Only keys that start with `AZDRIVE_` are
/// kept.
#[must_use]
pub fn parse_env_file(text: &str) -> Vars {
    let mut out = Vars::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").unwrap_or(line);
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        if !key.starts_with("AZDRIVE_") || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            continue;
        }
        let value = value.trim();
        let value = value
            .strip_prefix('"')
            .and_then(|v| v.strip_suffix('"'))
            .or_else(|| value.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))
            .unwrap_or(value);
        out.insert(key.to_string(), value.to_string());
    }
    out
}

/// Refuses `path` when it lies in the folder of the computer and somebody who is no administrator can change it: what lies there counts for every
/// user. A place somewhere else is not judged here.
///
/// # Errors
///
/// As [`perm::check_the_computers`].
pub fn check_place(vars: &Vars, path: &Path) -> Result<(), Failure> {
    perm::check_the_computers(&system_config_dir(vars), path)
}

/// Opens a file that this run reads. One that lies in the folder of the computer is refused when somebody who is no administrator can change it: the
/// run stops and does not go on without the file.
///
/// # Errors
///
/// As [`OpenFile::open`] and [`OpenFile::check_the_computers`].
pub fn open_file<'a>(vars: &Vars, path: &'a Path) -> Result<OpenFile<'a>, Failure> {
    let file = match OpenFile::open(path) {
        Ok(file) => file,
        Err(why) => {
            // Whose file it is tells a person more than that she may not read it.
            check_place(vars, path)?;
            return Err(why);
        }
    };
    file.check_the_computers(&system_config_dir(vars))?;
    Ok(file)
}

fn load_config(path: &Path, vars: &Vars) -> Result<Vars, Failure> {
    let file = open_file(vars, path)?;
    let bytes = file.read(MAX_CONFIG_BYTES)?;
    let text = String::from_utf8_lossy(&bytes);
    let values = parse_env_file(&text);
    if values.contains_key("AZDRIVE_PING_URL") {
        file.check_private("the config file holds a URL that is a secret")?;
    } else {
        file.check_not_writable("the config file")?;
    }
    Ok(values)
}

fn truthy(value: Option<&str>) -> bool {
    matches!(value.map(str::to_ascii_lowercase).as_deref(), Some("1" | "true" | "yes" | "on"))
}

/// The config file that a run with these arguments reads: the one that is named, or the first one that is there.
#[must_use]
pub fn file_of(parsed: &Parsed, vars: &Vars) -> Option<PathBuf> {
    let named = parsed.value("config").or_else(|| var(vars, "AZDRIVE_CONFIG")).map(PathBuf::from);
    named.or_else(|| {
        let folders = [config_dir(vars, parsed.has("system")), system_config_dir(vars)];
        folders.into_iter().map(|folder| folder.join("config")).find(|path| path.is_file())
    })
}

/// Reads the settings of this run.
///
/// # Errors
///
/// A failure (78) when a config file that was named is missing or too open, and the ones of [`check_place`].
pub fn resolve(parsed: &Parsed, vars: &Vars) -> Result<Settings, Failure> {
    let system = parsed.has("system");
    let (config_file, file) = match file_of(parsed, vars) {
        Some(path) => {
            if !path.is_file() {
                return Err(Failure::config(
                    "config-missing",
                    format!("the config file {} is not there", path.display()),
                ));
            }
            let values = load_config(&path, vars)?;
            (Some(path), values)
        }
        None => (None, Vars::new()),
    };
    let pick = |flag: &str, key: &str| -> Option<String> {
        parsed
            .value(flag)
            .map(str::to_string)
            .or_else(|| var(vars, key).map(str::to_string))
            .or_else(|| file.get(key).filter(|v| !v.is_empty()).cloned())
    };
    let mut prefix = pick("prefix", "AZDRIVE_PREFIX").unwrap_or_default();
    prefix = prefix.trim_start_matches('/').to_string();
    if !prefix.is_empty() && !prefix.ends_with('/') {
        prefix.push('/');
    }
    let config_dir = config_dir(vars, system);
    let state_dir = pick("state-dir", "AZDRIVE_STATE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| state_dir(vars, system));
    // Both can be in the folder of the computer: with --system, and for a user without a folder of his own.
    for dir in [&config_dir, &state_dir] {
        check_place(vars, dir)?;
    }
    Ok(Settings {
        config_file,
        link: pick("link", "AZDRIVE_LINK").map(PathBuf::from),
        recipient: pick("recipient", "AZDRIVE_RECIPIENT").map(PathBuf::from),
        secret_file: pick("secret-file", "AZDRIVE_SECRET_FILE").map(PathBuf::from),
        ping_url: pick("ping-url", "AZDRIVE_PING_URL"),
        prom_dir: pick("prom-dir", "AZDRIVE_PROM_DIR").map(PathBuf::from),
        prefix,
        folder: pick("folder", "AZDRIVE_FOLDER"),
        system,
        config_dir,
        state_dir,
        json: parsed.has("json")
            || truthy(var(vars, "AZDRIVE_JSON"))
            || truthy(file.get("AZDRIVE_JSON").map(String::as_str)),
        quiet: parsed.has("quiet")
            || truthy(var(vars, "AZDRIVE_QUIET"))
            || truthy(file.get("AZDRIVE_QUIET").map(String::as_str)),
        file,
        vars: vars.clone(),
    })
}

impl Settings {
    /// The link files to try, in order: the one that was named, the user's, the computer's.
    #[must_use]
    pub fn link_candidates(&self) -> Vec<PathBuf> {
        if let Some(path) = &self.link {
            return vec![path.clone()];
        }
        vec![
            config_dir(&self.vars, false).join("link.json"),
            system_config_dir(&self.vars).join("link.json"),
        ]
    }

    /// The public key files to try, in order: the one that was named, the user's, the computer's.
    #[must_use]
    pub fn recipient_candidates(&self) -> Vec<PathBuf> {
        if let Some(path) = &self.recipient {
            return vec![path.clone()];
        }
        vec![
            config_dir(&self.vars, false).join("recipient.pub"),
            system_config_dir(&self.vars).join("recipient.pub"),
        ]
    }
}
