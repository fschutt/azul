//! The payments (`azlin_token`) with the settings of the called function.

use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use azlin_fn::{Failed, Wrong};
use azlin_proto::dbs::{Handle, Mode};
use azlin_proto::hrana::{Client, HttpPost};
use azlin_proto::q::Db;
use azlin_proto::units::{UnixSecs, WorkerClock};
use azlin_regbase::{RegionId, RegionSet};
use azlin_token::heard::Inbox;
use azlin_token::paid::Plans;
use azlin_token::pay_asks::{For, SharedKey};
use azlin_token::providers::{keys_of, Http, Part, Providers};
use azlin_token::{Config, MapRoot, PriceConfig, Service, Stores};

use crate::settings::Settings;
use crate::web::Web;

/// The second it is.
#[must_use]
pub fn now() -> UnixSecs<WorkerClock> {
    // A clock before 1970 is second 0: every seal and every price is refused then.
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    let secs = since.map_or(0, |since| since.as_secs());
    UnixSecs::new(i64::try_from(secs).unwrap_or(i64::MAX))
}

/// The way out of the sandbox, with the hosts that lack the hybrid key exchange.
///
/// # Errors
///
/// `WITHOUT_HYBRID` is no table, or a reason is missing.
pub fn web(settings: &Settings) -> Result<Web, Wrong> {
    Web::new(&settings.table("WITHOUT_HYBRID")?)
}

/// What the payments ask for by a name, from the settings of this program.
///
/// `DEV` and `LONG_LIVED` are never set: this program has no test vouchers and gives nobody a key to files.
fn config(settings: &Settings) -> Result<Config, Wrong> {
    let names = settings.get("ISSUER_KEY_NAMES").map(names_only);
    let get = |name: &str| {
        let setting = match name {
            "TOKEN_MASTER" => "SEAL_KEYS",
            "WEBHOOK_SECRET" => "CASH_SECRET",
            "DRIVE_MAC_REQUIRED" => return Some("1".to_string()),
            "ISSUER_KEYS" if names.is_some() => return names.clone(),
            // Whoever only shows the offers says that cash can be paid with, and makes no code of an order.
            "CASH_KEY" if settings.get("CASH_KEY").is_none() => {
                return settings.get("CASH_MAIL_TO").map(|_| "none".to_string());
            }
            "BASE_URL" | "CASH_KEY" | "CASH_MAIL_TO" | "CREDITS" | "CREDITS_TICKET_KEY"
            | "ISSUER_KEYS" => name,
            _ => return None,
        };
        settings.get(setting).map(str::to_string)
    };
    Config::from_settings(&get).map_err(Failed)
}

/// `1TB/2026, 5TB/2026` as the payments read their keys, without a key: it says which sizes are sold.
fn names_only(names: &str) -> String {
    let names: BTreeMap<&str, &str> = names
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(|name| (name, ""))
        .collect();
    serde_json::to_string(&names).unwrap_or_default()
}

/// The payment companies, with the keys that a function of `part` needs.
fn providers(settings: &Settings, part: Part) -> Result<Providers, Wrong> {
    let mut table = settings.table("PROVIDER_SETTINGS")?;
    for (name, key) in settings.table("PROVIDER_KEYS")? {
        if table.insert(name.clone(), key).is_some() {
            return Err(Failed(format!(
                "{name} stands in PROVIDER_SETTINGS and in PROVIDER_KEYS"
            )));
        }
    }
    let get = |name: &str| match name {
        "PROVIDERS" => settings.get(name).map(str::to_string),
        name => table.get(name).cloned(),
    };
    let keys = keys_of(part, &get).map_err(Failed)?;
    Providers::build_part(part, keys, false, settings.need("BASE_URL")?).map_err(Failed)
}

fn database<H: HttpPost>(
    settings: &Settings,
    http: H,
    url: &str,
    token: &str,
) -> Result<Client<H>, Wrong> {
    let token = settings.need(token)?.to_string();
    Ok(Client::new(http, settings.need(url)?, Some(token)))
}

/// The payments. `part`: which keys of the payment companies this function has; `None` for one that has nothing to do with
/// them.
///
/// # Errors
///
/// A setting is missing or does not read, or there is a key that this function has no use for.
pub fn service(settings: &Settings, part: Option<Part>) -> Result<Service<Web>, Wrong> {
    let ctl = database(settings, web(settings)?, "CTL_URL", "CTL_TOKEN")?;
    let books = database(settings, web(settings)?, "BOOKS_URL", "BOOKS_TOKEN")?;
    let dbs = Stores {
        ctl: Handle::new(Db::Ctl, ctl.clone(), Mode::Refuse),
        // One address for both: a statement of the one may name a table of the other.
        accounts: Handle::new(Db::Accounts, books.clone(), Mode::Count),
        biz: Handle::new(Db::Biz, books, Mode::Count),
    };
    let prices = PriceConfig {
        map_root: MapRoot::read(settings.need("MAP_ROOT")?),
        cluster: settings.need("CLUSTER")?.to_string(),
    };
    let mut service = Service::new(ctl, config(settings)?)
        .with_prices(prices)
        .with_clock(Box::new(|| now().get()));
    service.dbs = dbs;
    Ok(match part {
        None => service,
        Some(part) => {
            let http: Box<dyn Http> = Box::new(web(settings)?);
            service.with_providers(providers(settings, part)?, Some(http))
        }
    })
}

/// The database of the deliveries.
///
/// # Errors
///
/// A setting is missing.
pub fn inbox(settings: &Settings) -> Result<Inbox<Web>, Wrong> {
    let client = database(settings, web(settings)?, "INBOX_URL", "INBOX_TOKEN")?;
    Ok(Inbox::new(client))
}

/// What each plan gives, with the regions of `REGIONS`.
///
/// # Errors
///
/// `REGIONS` is no list of numbers.
pub fn plans(settings: &Settings) -> Result<Plans, Wrong> {
    let text = settings.need("REGIONS")?;
    let wrong = || Failed(format!("REGIONS is no list of regions, as 1,2: {text}"));
    let regions = text
        .split(',')
        .map(|number| number.trim().parse().map(RegionId::new))
        .collect::<Result<Vec<RegionId>, _>>()
        .map_err(|_| wrong())?;
    let regions = RegionSet::new(regions).map_err(|_| wrong())?;
    Ok(Plans { regions })
}

/// The key in the setting `name`.
///
/// # Errors
///
/// It is missing, or no key.
pub fn shared_key(settings: &Settings, name: &str, whom: For) -> Result<SharedKey, Wrong> {
    SharedKey::parse(settings.need(name)?, whom).map_err(|why| Failed(format!("{name}: {why}")))
}

#[cfg(test)]
#[path = "desk_test.rs"]
mod tests;
