//! The outside world of "Get a domain": the files the two journals are kept in, the clock, and, in a
//! sample run, the simulators of the two registrars.
//!
//! A run for users has a journal file for each registrar in the folder of the workspace and the real
//! clock. A `--sample` run and the scenes have journals in memory, a clock that only counts, and the
//! web of the testbeds: one Cloudflare account with its Registrar and one Epik account, each with a
//! few names to sell, to refuse and to hold back. Only the ledgers of the simulators "bill". Nothing
//! here reaches a real registrar.

use std::{
    path::Path,
    sync::{Arc, Mutex, PoisonError},
};

use azul_storage::transport::{HttpCall, HttpReply, Method, Transport};
use azworkspace_core::{
    providers::{ProviderId, Site},
    registrar::{FileJournal, JournalStore, MemoryJournal},
    timing::{iso_from_unix, CountingPace, Pace, SystemPace},
};
use azworkspace_testbeds::{
    cloudflare_account::{CloudflareAccount, Rights},
    net::VirtualNet,
    provider_sims::{EpikOffer, ProviderSim},
    registrar_sim::Offer,
};

use crate::{ws_buy::Seller, ws_vm_fakes::Lose};

/// The file, in the folder of the workspace, that holds the limits of the spending.
pub(crate) const LIMITS_FILE: &str = "registrar-limits.json";

/// The Cloudflare key of the sample account: the one every scene types (it may use the Registrar).
pub(crate) const SAMPLE_BUY_TOKEN: &str = crate::ws_fakes::SAMPLE_CF_TOKEN;

/// A key of the sample account that can change DNS and cannot use the Registrar.
pub(crate) const SAMPLE_DNS_ONLY_TOKEN: &str = "sample-cloudflare-dns-only-key-0000000";

/// The key of the sample Epik account.
pub(crate) const SAMPLE_EPIK_KEY: &str = "sample-epik-key-0000-0000";

/// A name the sample Cloudflare sells for 10.46 USD.
pub(crate) const NAME_FREE: &str = "fresh-start.com";

/// A name the sample Cloudflare calls premium.
pub(crate) const NAME_PREMIUM: &str = "short-name.com";

/// A name the sample Cloudflare says is taken (the registry's answer said it looked free).
pub(crate) const NAME_TAKEN: &str = "taken-name.com";

/// An ending the sample Cloudflare does not sell through its API.
pub(crate) const NAME_NOT_API: &str = "odd-ending.xx";

/// A name the sample Epik sells for 12.99 USD.
pub(crate) const NAME_EPIK: &str = "epik-fresh.com";

/// The web of a sample run for the two registrars, and a way to lose the next purchase call.
#[derive(Clone)]
pub(crate) struct BuyWorld {
    net: VirtualNet,
    account: CloudflareAccount,
    epik: Arc<ProviderSim>,
    epik_base: String,
    lose: Arc<Mutex<Option<Lose>>>,
    /// The names the registry says expire on a day: `(name, seconds since 1970)`.
    expiry: Arc<Mutex<Vec<(String, i64)>>>,
}

impl Default for BuyWorld {
    fn default() -> BuyWorld {
        BuyWorld::new()
    }
}

impl BuyWorld {
    /// A Cloudflare account that can pay, with names for sale, and an Epik account with 20 dollars.
    pub(crate) fn new() -> BuyWorld {
        let net = VirtualNet::new();
        let account = CloudflareAccount::new();
        account.add_token(SAMPLE_BUY_TOKEN, Rights::ALL);
        account.add_token(SAMPLE_DNS_ONLY_TOKEN, Rights::DNS_ONLY);
        account.registrar.sell(NAME_FREE, "10.46");
        account.registrar.sell_premium(NAME_PREMIUM, "2400.00");
        account.registrar.offer(NAME_TAKEN, Offer::Taken);
        account.registrar.offer(NAME_NOT_API, Offer::NotViaApi);
        account.install(&net);
        let epik = ProviderSim::new(ProviderId::Epik, &[("api_key", SAMPLE_EPIK_KEY)]);
        epik.mount(&net);
        epik.epik_balance("20.00");
        epik.epik_offer(EpikOffer { domain: NAME_EPIK.to_string(), available: true, reason: String::new(), premium: false, price_cents: 1299, renewal_cents: 1599 });
        let epik_base = match epik.site() {
            Site::Local(base) => base,
            Site::Production => String::new(),
        };
        BuyWorld { net, account, epik, epik_base, lose: Arc::new(Mutex::new(None)), expiry: Arc::new(Mutex::new(Vec::new())) }
    }

    /// The Cloudflare account: a scene sets its names, its plan and its funds, and reads its ledger.
    pub(crate) fn account(&self) -> &CloudflareAccount {
        &self.account
    }

    /// The Epik account.
    pub(crate) fn epik(&self) -> &Arc<ProviderSim> {
        &self.epik
    }

    /// Where the app calls Epik in a sample run (the loopback address of the simulator).
    pub(crate) fn epik_site(&self) -> Site {
        Site::Local(self.epik_base.clone())
    }

    /// The next call that buys a name is lost, one way or the other.
    pub(crate) fn lose_next_purchase(&self, lose: Lose) {
        *self.lose.lock().unwrap_or_else(PoisonError::into_inner) = Some(lose);
    }

    /// The registry says `name` runs out in `days` days (negative: it ran out).
    pub(crate) fn expire_in(&self, name: &str, days: i64) {
        let now = i64::try_from(azul_appkit::update::unix_now()).unwrap_or(0);
        let at = now.saturating_add(days.saturating_mul(86_400));
        let mut table = self.expiry.lock().unwrap_or_else(PoisonError::into_inner);
        table.retain(|(known, _)| known != name);
        table.push((name.to_string(), at));
    }

    fn expires_at(&self, name: &str) -> Option<i64> {
        self.expiry.lock().unwrap_or_else(PoisonError::into_inner).iter().find(|(known, _)| known == name).map(|(_, at)| *at)
    }

    /// The answer of this world to a call, when the call is one of its own: the registrars, and the
    /// registry for the names a scene taught it. `None` for every other call.
    pub(crate) fn answer(&self, call: &HttpCall) -> Option<Result<HttpReply, String>> {
        let url = call.url.as_str();
        let to_cloudflare = url.contains("api.cloudflare.com/client/v4/accounts");
        let to_epik = !self.epik_base.is_empty() && url.starts_with(&self.epik_base);
        if !to_cloudflare && !to_epik {
            // the registry: only for the names a scene taught it
            let (_, name) = url.rsplit_once("/domain/")?;
            return self.expires_at(name).map(|at| Ok(rdap_reply(name, at)));
        }
        if self.buys(call) {
            let lose = self.lose.lock().unwrap_or_else(PoisonError::into_inner).take();
            match lose {
                Some(Lose::Before) => return Some(Err("connection refused".to_string())),
                Some(Lose::After) => {
                    let _handled = self.net.send(call);
                    return Some(Err("connection reset by peer".to_string()));
                }
                None => {}
            }
        }
        Some(self.net.send(call))
    }

    /// Whether the call is the one that buys a name: the register call of Cloudflare or the create
    /// call of Epik.
    fn buys(&self, call: &HttpCall) -> bool {
        let path = call.url.split('?').next().unwrap_or_default();
        call.method == Method::Post && (path.ends_with("/registrar/registrations") || path.ends_with("/create"))
    }
}

impl Transport for BuyWorld {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        self.answer(call).unwrap_or_else(|| self.net.send(call))
    }
}

/// What the registry of a sample run says about a name that runs out at `expires` (seconds since 1970).
fn rdap_reply(name: &str, expires: i64) -> HttpReply {
    let registered = iso_from_unix(expires.saturating_sub(365 * 86_400));
    let expires = iso_from_unix(expires);
    let body = format!(
        r#"{{"ldhName":"{name}","status":["active"],"events":[{{"eventAction":"registration","eventDate":"{registered}"}},{{"eventAction":"expiration","eventDate":"{expires}"}}],"entities":[{{"roles":["registrar"],"publicIds":[{{"type":"IANA Registrar ID","identifier":"1068"}}],"vcardArray":["vcard",[["fn",{{}},"text","NameCheap, Inc."]]]}}],"nameservers":[]}}"#
    );
    HttpReply { status: 200, headers: vec![("Content-Type".to_string(), "application/rdap+json".to_string())], body: body.into_bytes() }
}

/// What the buying of a domain touches besides the web: copied into each job.
#[derive(Clone)]
pub(crate) struct BuyServices {
    /// `None`: each journal is a file in the folder of the workspace. `Some`: one in memory for each
    /// registrar, in the order of [`Seller::index`].
    pub(crate) journals: Option<[Arc<dyn JournalStore>; 2]>,
    /// The clock and the waiting: a sample run only counts.
    pub(crate) pace: Arc<dyn Pace>,
    /// The simulators of a sample run; `None` in a run for users.
    pub(crate) world: Option<BuyWorld>,
    /// `None`: the limits are a file in the folder of the workspace. `Some`: a place in memory.
    pub(crate) limits: Option<Arc<dyn JournalStore>>,
}

impl BuyServices {
    /// The real world: the files and the real clock.
    pub(crate) fn real() -> BuyServices {
        BuyServices { journals: None, pace: Arc::new(SystemPace), world: None, limits: None }
    }

    /// The stand-ins: journals in memory, a clock that only counts, and `world`.
    pub(crate) fn sample(world: BuyWorld) -> BuyServices {
        let now = i64::try_from(azul_appkit::update::unix_now()).unwrap_or(0);
        let journals: [Arc<dyn JournalStore>; 2] = [Arc::new(MemoryJournal::new()), Arc::new(MemoryJournal::new())];
        BuyServices { journals: Some(journals), pace: Arc::new(CountingPace::at(now)), world: Some(world), limits: Some(Arc::new(MemoryJournal::new())) }
    }

    /// The journal of `seller`: the file in `dir`, or the one in memory of a sample run.
    pub(crate) fn journal_in(&self, dir: &Path, seller: Seller) -> Arc<dyn JournalStore> {
        match &self.journals {
            Some(journals) => journals[seller.index()].clone(),
            None => Arc::new(FileJournal::new(&dir.join(seller.journal_file()))),
        }
    }

    /// Where the limits of the spending are kept: the file in `dir`, or the place in memory of a sample run.
    pub(crate) fn limits_in(&self, dir: &Path) -> Arc<dyn JournalStore> {
        match &self.limits {
            Some(store) => store.clone(),
            None => Arc::new(FileJournal::new(&dir.join(LIMITS_FILE))),
        }
    }

    /// Where Epik is called: its real address, or the simulator's in a sample run.
    pub(crate) fn epik_site(&self) -> Site {
        self.world.as_ref().map_or(Site::Production, BuyWorld::epik_site)
    }
}

#[cfg(test)]
#[path = "ws_buy_fakes_test.rs"]
mod tests;
