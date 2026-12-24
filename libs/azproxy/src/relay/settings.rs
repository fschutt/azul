//! The caps of a relay as a list of names with their ranges: what `azproxy relay settings` shows and sets, and what the screen "SQL defaults" draws.

use std::path::Path;

use azdrive_cli::tools::exit::Failure;
use serde_json::{json, Value as Json};

use super::{
    command::{config_of, refused},
    store::{self, RelayConfig},
};

/// One number of a relay.
pub struct Setting {
    pub name: &'static str,
    pub least: u64,
    pub most: u64,
    get: fn(&RelayConfig) -> u64,
    set: fn(&mut RelayConfig, u64),
}

fn size(value: u64) -> usize {
    usize::try_from(value).unwrap_or(usize::MAX)
}

macro_rules! setting {
    ($field:ident, $least:expr, $most:expr) => {
        Setting { name: stringify!($field), least: $least, most: $most, get: |config| config.$field, set: |config, value| config.$field = value }
    };
    ($field:ident, $least:expr, $most:expr, size) => {
        Setting { name: stringify!($field), least: $least, most: $most, get: |config| config.$field as u64, set: |config, value| config.$field = size(value) }
    };
}

/// The numbers that a person may change. The ranges are the ones [`RelayConfig::from_toml`] keeps.
pub static SETTINGS: [Setting; 10] = [
    setting!(max_running, 1, 256, size),
    setting!(max_read_queue, 0, 16_384, size),
    setting!(max_write_queue, 0, 4_096, size),
    setting!(queue_deadline_ms, 0, 60_000),
    setting!(cache_ttl_s, 0, 3_600),
    setting!(cache_max_mb, 0, 256, size),
    setting!(row_cap, 1, 100_000, size),
    setting!(stmts_per_10s, 1, 100_000),
    setting!(pool_max, 1, 64, size),
    setting!(backend_timeout_s, 1, 120),
];
/// The most columns that can be marked secret.
const MAX_COLUMNS: usize = 256;

/// Changes one setting: a number of [`SETTINGS`], `only_our_writes=on|off`, or `secret_columns=a,b,c`.
///
/// # Errors
///
/// A sentence for a name that is not known or a value that is out of its range.
pub fn change(config: &mut RelayConfig, word: &str) -> Result<(), String> {
    let (name, value) = word.split_once('=').ok_or_else(|| format!("{word:?} is not NAME=VALUE"))?;
    if name == "secret_columns" {
        let columns: Vec<String> = value.split(',').map(str::trim).filter(|column| !column.is_empty()).map(str::to_string).collect();
        if columns.len() > MAX_COLUMNS || columns.iter().any(|column| column.len() > 64 || !column.bytes().all(|b| b.is_ascii_alphanumeric() || b"_$.".contains(&b))) {
            return Err(format!("secret_columns takes up to {MAX_COLUMNS} names of columns, with commas between them"));
        }
        config.secret_columns = columns;
        config.set.insert("secret_columns");
        return Ok(());
    }
    if name == "only_our_writes" {
        config.only_our_writes = match value {
            "on" => true,
            "off" => false,
            _ => return Err("only_our_writes is on or off".to_string()),
        };
        config.set.insert("only_our_writes");
        return Ok(());
    }
    let setting = SETTINGS.iter().find(|setting| setting.name == name).ok_or_else(|| format!("{name:?} is no setting of a relay ({}, only_our_writes, secret_columns)", SETTINGS.iter().map(|setting| setting.name).collect::<Vec<_>>().join(", ")))?;
    let number: u64 = value.parse().ok().filter(|number| (setting.least..=setting.most).contains(number)).ok_or_else(|| format!("{name} is from {} to {}", setting.least, setting.most))?;
    (setting.set)(config, number);
    config.set.insert(setting.name);
    Ok(())
}

/// The settings with their values, their built-in values and their ranges.
#[must_use]
pub fn to_json(config: &RelayConfig) -> Json {
    let usual = RelayConfig::default();
    json!({
        "ok": true,
        "settings": SETTINGS.iter().map(|setting| json!({ "name": setting.name, "value": (setting.get)(config), "usual": (setting.get)(&usual), "least": setting.least, "most": setting.most })).collect::<Vec<_>>(),
        "secret_columns": config.secret_columns,
        "only_our_writes": config.only_our_writes,
        "who_may_write": config.who_may_write.word(),
        "mode": config.mode.word(),
        "address": config.address,
        "tls": config.tls.word(),
        "secret_name": config.secret_name,
        "engine": config.engine.word(),
    })
}

/// `azproxy relay settings [NAME=VALUE...]`: all of the changes, or none.
///
/// # Errors
///
/// A refusal: the site has no database ([`crate::outcome::NO_DATABASE`]), its configuration cannot be used, or what [`change`] says.
pub fn run(words: &[String], relay_dir: &Path, as_json: bool) -> Result<String, Failure> {
    let mut config = config_of(relay_dir)?;
    for word in words {
        change(&mut config, word).map_err(refused)?;
    }
    if !words.is_empty() {
        store::save_config(relay_dir, &config).map_err(refused)?;
    }
    Ok(if as_json {
        crate::json::pretty(&to_json(&config))
    } else {
        SETTINGS.iter().map(|setting| format!("{}={}\n", setting.name, (setting.get)(&config))).chain([format!("only_our_writes={}\n", if config.only_our_writes { "on" } else { "off" }), format!("secret_columns={}\n", config.secret_columns.join(","))]).collect()
    })
}

#[cfg(test)]
#[path = "settings_test.rs"]
mod tests;
