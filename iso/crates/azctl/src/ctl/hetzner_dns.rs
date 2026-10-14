//! Hetzner DNS through either of its two APIs (`hetzner.dns_api` in ctl.toml): the DNS
//! Console's API ([`Legacy`], `dns.hetzner.com/api/v1`, one record per value, an `Auth-API-Token`)
//! or the Cloud API's zones ([`Cloud`], `api.hetzner.cloud/v1/zones/{zone}/rrsets`, one RRSet per
//! name and type, a project token). `lb sync` keeps the failover domain's node records with it,
//! `cert issue --failover` its DNS-01 TXT records (acme.rs), and `azctl dns check`
//! asks both APIs which one answers the configured token.
//!
//! UNVERIFIED: the Cloud API's shapes here (the `rrsets` list and its pagination, `POST
//! /zones/{z}/rrsets`, the `set_records` / `add_records` / `remove_records` actions, TXT values in
//! quotes) are written from Hetzner's documentation as best known on 2026-10-10 and were never
//! sent to the live API; `iso/fixtures/hetzner-cloud-dns/` holds the same assumed shapes. The
//! first semi-live server checks them: `azctl dns check`, then `lb sync --dry-run`.

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::{json, Value};

use super::config::HetznerDnsApi;
use super::providers::{Api, Probe, Provider};

/// The most pages of records one listing reads (50 RRSets a page on the Cloud API, 100 records
/// on the legacy one): a failover zone holds one record per node.
pub const MAX_PAGES: u32 = 40;

/// The Cloud API's page size for RRSets (its maximum).
pub const CLOUD_PER_PAGE: u32 = 50;

/// One name and type of the zone with its values: the Cloud API's RRSet, or the legacy API's
/// records of the same name and type folded together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordSet {
    /// Relative to the zone (`n1`, `_acme-challenge`, `@`).
    pub name: String,
    /// The record type (`A`, `TXT`); with the name the key a sync compares by.
    pub typ: String,
    /// The values, TXT values without their quotes.
    pub values: Vec<String>,
    /// The legacy API's record ids, one per value in the same order; empty for the Cloud API.
    pub ids: Vec<String>,
}

/// A zone at Hetzner DNS, whichever API holds it.
#[async_trait::async_trait]
pub trait Zone: Send + Sync {
    /// Which API this is: the tests check that the configured API picks the right zone type.
    #[cfg(test)]
    fn api(&self) -> HetznerDnsApi;
    /// Every name and type of the zone.
    async fn record_sets(&self) -> anyhow::Result<Vec<RecordSet>>;
    /// `name` / `typ` holds exactly `value` afterwards: created with `ttl`, or its values replaced
    /// (`existing`: what [`Zone::record_sets`] said it holds now).
    async fn set_one(
        &self,
        name: &str,
        typ: &str,
        value: &str,
        ttl: u32,
        existing: Option<&RecordSet>,
    ) -> anyhow::Result<()>;
    /// A TXT value at `name` next to any other there (DNS-01: the wildcard's and the apex's at the
    /// same name); the handle [`Zone::remove_txt`] takes.
    async fn add_txt(&self, name: &str, value: &str, ttl: u32) -> anyhow::Result<String>;
    /// Removes the one TXT value [`Zone::add_txt`] added.
    async fn remove_txt(&self, handle: &str) -> anyhow::Result<()>;
}

/// The zone `zone_id` through the API `api.cfg.hetzner.dns_api` names.
pub fn zone<'a>(api: &'a Api, zone_id: &str) -> Box<dyn Zone + 'a> {
    match api.cfg.hetzner.dns_api {
        HetznerDnsApi::Legacy => Box::new(Legacy {
            api,
            zone_id: zone_id.to_string(),
        }),
        HetznerDnsApi::Cloud => Box::new(Cloud {
            api,
            zone: zone_id.to_string(),
        }),
    }
}

/// `value` without one pair of surrounding double quotes (a TXT value as both APIs may give it).
pub fn unquote(value: &str) -> String {
    value
        .strip_prefix('"')
        .and_then(|v| v.strip_suffix('"'))
        .unwrap_or(value)
        .to_string()
}

/// A TXT value as the Cloud API takes it: in double quotes (a zone file's character string). The
/// values written here are DNS-01 digests (base64url): nothing inside needs escaping.
pub fn cloud_txt(value: &str) -> String {
    format!("\"{value}\"")
}

/// A record's value as the zone holds it, for comparing: TXT without its quotes.
fn plain(typ: &str, value: &str) -> String {
    if typ.eq_ignore_ascii_case("TXT") {
        unquote(value)
    } else {
        value.to_string()
    }
}

/// The page after `page` from a listing's `meta.pagination` (none: the last page, or no meta).
fn next_page(v: &Value, page: u32) -> Option<u32> {
    let p = &v["meta"]["pagination"];
    if let Some(n) = p["next_page"].as_u64() {
        return u32::try_from(n).ok().filter(|n| *n > page);
    }
    let last = p["last_page"].as_u64()?;
    let next = page.checked_add(1)?;
    (u64::from(next) <= last).then_some(next)
}

/// The DNS Console's API (`dns.hetzner.com/api/v1`): one record per value, `zone_id` a string.
pub struct Legacy<'a> {
    /// The provider calls (live, a stand-in, the fixtures).
    pub api: &'a Api,
    /// The DNS Console's zone id (`hetzner.failover_zone_id`); every record call names it.
    pub zone_id: String,
}

#[async_trait::async_trait]
impl Zone for Legacy<'_> {
    #[cfg(test)]
    fn api(&self) -> HetznerDnsApi {
        HetznerDnsApi::Legacy
    }

    async fn record_sets(&self) -> anyhow::Result<Vec<RecordSet>> {
        let mut folded: BTreeMap<(String, String), RecordSet> = BTreeMap::new();
        let mut page = 1u32;
        loop {
            // page 1 without a page parameter: the path the recorded fixtures and the old code use
            let path = if page == 1 {
                format!("/records?zone_id={}", self.zone_id)
            } else {
                format!("/records?zone_id={}&page={page}", self.zone_id)
            };
            let v = self
                .api
                .call(Provider::HetznerDns, "GET", &path, None)
                .await?;
            for r in v["records"].as_array().map(Vec::as_slice).unwrap_or(&[]) {
                let (Some(name), Some(typ)) = (r["name"].as_str(), r["type"].as_str()) else {
                    continue;
                };
                let e = folded
                    .entry((name.to_string(), typ.to_string()))
                    .or_insert_with(|| RecordSet {
                        name: name.to_string(),
                        typ: typ.to_string(),
                        values: Vec::new(),
                        ids: Vec::new(),
                    });
                e.values.push(plain(typ, r["value"].as_str().unwrap_or("")));
                e.ids.push(r["id"].as_str().unwrap_or("").to_string());
            }
            match next_page(&v, page) {
                Some(n) if n <= MAX_PAGES => page = n,
                Some(_) => anyhow::bail!(
                    "Hetzner DNS: zone {} lists more than {MAX_PAGES} pages of records",
                    self.zone_id
                ),
                None => break,
            }
        }
        Ok(folded.into_values().collect())
    }

    async fn set_one(
        &self,
        name: &str,
        typ: &str,
        value: &str,
        ttl: u32,
        existing: Option<&RecordSet>,
    ) -> anyhow::Result<()> {
        let body =
            json!({"zone_id": self.zone_id, "type": typ, "name": name, "value": value, "ttl": ttl});
        let ids: &[String] = existing.map(|e| e.ids.as_slice()).unwrap_or(&[]);
        match ids.split_first() {
            Some((first, rest)) if !first.is_empty() => {
                let path = format!("/records/{first}");
                self.api
                    .call(Provider::HetznerDns, "PUT", &path, Some(body))
                    .await?;
                // the name holds one value afterwards: the others go
                for id in rest.iter().filter(|id| !id.is_empty()) {
                    let path = format!("/records/{id}");
                    self.api
                        .call(Provider::HetznerDns, "DELETE", &path, None)
                        .await?;
                }
            }
            _ => {
                self.api
                    .call(Provider::HetznerDns, "POST", "/records", Some(body))
                    .await?;
            }
        }
        Ok(())
    }

    async fn add_txt(&self, name: &str, value: &str, ttl: u32) -> anyhow::Result<String> {
        let mut body = super::acme::hetzner_txt_record(&self.zone_id, name, value);
        body["ttl"] = json!(ttl);
        let r = self
            .api
            .call(Provider::HetznerDns, "POST", "/records", Some(body))
            .await?;
        r["record"]["id"]
            .as_str()
            .filter(|id| !id.is_empty())
            .map(String::from)
            .ok_or_else(|| anyhow::anyhow!("Hetzner DNS: no record id in {r}"))
    }

    async fn remove_txt(&self, handle: &str) -> anyhow::Result<()> {
        let path = format!("/records/{handle}");
        self.api
            .call(Provider::HetznerDns, "DELETE", &path, None)
            .await?;
        Ok(())
    }
}

/// The Cloud API's zones (`api.hetzner.cloud/v1/zones/{zone}`): one RRSet per name and type;
/// `zone` is the zone's id or its name.
pub struct Cloud<'a> {
    /// The provider calls (live, a stand-in, the fixtures).
    pub api: &'a Api,
    /// The zone's numeric id or its name: the Cloud API takes either in the path.
    pub zone: String,
}

impl Cloud<'_> {
    fn rrset_path(&self, name: &str, typ: &str) -> String {
        format!("/zones/{}/rrsets/{name}/{typ}", self.zone)
    }
}

#[async_trait::async_trait]
impl Zone for Cloud<'_> {
    #[cfg(test)]
    fn api(&self) -> HetznerDnsApi {
        HetznerDnsApi::Cloud
    }

    async fn record_sets(&self) -> anyhow::Result<Vec<RecordSet>> {
        let mut out = Vec::new();
        let mut page = 1u32;
        loop {
            let path = format!(
                "/zones/{}/rrsets?per_page={CLOUD_PER_PAGE}&page={page}",
                self.zone
            );
            let v = self
                .api
                .call(Provider::HetznerCloudDns, "GET", &path, None)
                .await?;
            for r in v["rrsets"].as_array().map(Vec::as_slice).unwrap_or(&[]) {
                let (Some(name), Some(typ)) = (r["name"].as_str(), r["type"].as_str()) else {
                    continue;
                };
                let values = r["records"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or(&[])
                    .iter()
                    .filter_map(|x| x["value"].as_str())
                    .map(|x| plain(typ, x))
                    .collect();
                out.push(RecordSet {
                    name: name.to_string(),
                    typ: typ.to_string(),
                    values,
                    ids: Vec::new(),
                });
            }
            match next_page(&v, page) {
                Some(n) if n <= MAX_PAGES => page = n,
                Some(_) => anyhow::bail!(
                    "Hetzner DNS (Cloud API): zone {} lists more than {MAX_PAGES} pages of RRSets",
                    self.zone
                ),
                None => break,
            }
        }
        Ok(out)
    }

    async fn set_one(
        &self,
        name: &str,
        typ: &str,
        value: &str,
        ttl: u32,
        existing: Option<&RecordSet>,
    ) -> anyhow::Result<()> {
        let value = if typ.eq_ignore_ascii_case("TXT") {
            cloud_txt(value)
        } else {
            value.to_string()
        };
        match existing {
            Some(_) => {
                let path = format!("{}/actions/set_records", self.rrset_path(name, typ));
                let body = json!({"records": [{"value": value}]});
                self.api
                    .call(Provider::HetznerCloudDns, "POST", &path, Some(body))
                    .await?;
            }
            None => {
                let path = format!("/zones/{}/rrsets", self.zone);
                let body =
                    json!({"name": name, "type": typ, "ttl": ttl, "records": [{"value": value}]});
                self.api
                    .call(Provider::HetznerCloudDns, "POST", &path, Some(body))
                    .await?;
            }
        }
        Ok(())
    }

    async fn add_txt(&self, name: &str, value: &str, ttl: u32) -> anyhow::Result<String> {
        // add_records makes the RRSet when there is none (UNVERIFIED, see the module doc)
        let path = format!("{}/actions/add_records", self.rrset_path(name, "TXT"));
        let body = json!({"ttl": ttl, "records": [{"value": cloud_txt(value)}]});
        self.api
            .call(Provider::HetznerCloudDns, "POST", &path, Some(body))
            .await?;
        // the handle names the RRSet and the value: removing it leaves any other value there
        Ok(serde_json::to_string(&[name, value])?)
    }

    async fn remove_txt(&self, handle: &str) -> anyhow::Result<()> {
        let [name, value]: [String; 2] = serde_json::from_str(handle)
            .map_err(|e| anyhow::anyhow!("not a TXT handle of the Cloud API ({e}): {handle}"))?;
        let path = format!("{}/actions/remove_records", self.rrset_path(&name, "TXT"));
        let body = json!({"records": [{"value": cloud_txt(&value)}]});
        self.api
            .call(Provider::HetznerCloudDns, "POST", &path, Some(body))
            .await?;
        Ok(())
    }
}

// ---- `azctl dns check` -----------------------------------------------------------------------

/// What one API said to the configured token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Answer {
    /// 200: the API serves this token; `zones` it sees, `zone_found` whether the failover zone is
    /// among them (none: no failover zone configured).
    Answered {
        zones: u64,
        zone_found: Option<bool>,
    },
    /// 401 / 403: the token is not one of this API's.
    Denied,
    /// 404 / 410 / a redirect: the API (or this path of it) is gone.
    Gone { status: u16 },
    /// Any other status.
    Error { status: u16 },
    /// No answer (DNS, TLS, a timeout) or no token to send.
    Unreachable { error: String },
}

impl Answer {
    /// The API serves the token (and the zone, when `zone` is asked for).
    fn serves(&self, zone: bool) -> bool {
        match self {
            Answer::Answered { zone_found, .. } => !zone || *zone_found == Some(true),
            _ => false,
        }
    }

    fn words(&self) -> String {
        match self {
            Answer::Answered { zones, zone_found } => format!(
                "answers: {zones} zone(s){}",
                match zone_found {
                    Some(true) => ", the failover zone among them",
                    Some(false) => ", the failover zone NOT among them",
                    None => "",
                }
            ),
            Answer::Denied => "refuses the token (401/403)".into(),
            Answer::Gone { status } => format!("gone ({status})"),
            Answer::Error { status } => format!("answered {status}"),
            Answer::Unreachable { error } => format!("no answer: {error}"),
        }
    }
}

/// One API's line of `dns check`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ApiCheck {
    /// Which API was asked.
    pub api: HetznerDnsApi,
    /// The URL asked (`GET <base>/zones`).
    pub url: String,
    /// What it said; the verdict and the GUI read it.
    pub answer: Answer,
}

/// `azctl dns check --json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CheckDoc {
    /// `hetzner.dns_api` as configured now.
    pub configured: HetznerDnsApi,
    /// `hetzner.failover_zone_id` (none: the failover domain is not configured).
    pub zone_id: Option<String>,
    /// The failover domain's name (a Cloud zone may be named by it).
    pub domain: String,
    /// Both APIs' answers, legacy first.
    pub apis: Vec<ApiCheck>,
    /// The API to configure (none: neither answers the token).
    pub recommended: Option<HetznerDnsApi>,
    /// The configured API answers and sees the zone (when one is configured).
    pub ok: bool,
    /// What to do, in a sentence.
    pub advice: String,
}

/// The answer of a `GET /zones` probe; `zone_id` / `domain` name the failover zone.
pub fn classify(p: &Probe, zone_id: Option<&str>, domain: &str) -> Answer {
    let Some(status) = p.status else {
        return Answer::Unreachable {
            error: p.error.clone().unwrap_or_else(|| "no answer".into()),
        };
    };
    match status {
        200..=299 => {
            let zones = p.body["zones"].as_array().map(Vec::as_slice).unwrap_or(&[]);
            let total = p.body["meta"]["pagination"]["total_entries"]
                .as_u64()
                .unwrap_or(zones.len() as u64);
            let zone_found = zone_id.map(|id| {
                let domain = domain.trim_end_matches('.').to_ascii_lowercase();
                zones.iter().any(|z| {
                    let by_id = match &z["id"] {
                        Value::String(s) => s == id,
                        Value::Number(n) => n.to_string() == id,
                        _ => false,
                    };
                    let name = z["name"].as_str().unwrap_or("").trim_end_matches('.');
                    let by_name = !name.is_empty()
                        && (name.eq_ignore_ascii_case(id) || name.eq_ignore_ascii_case(&domain));
                    by_id || by_name
                })
            });
            Answer::Answered {
                zones: total,
                zone_found,
            }
        }
        401 | 403 => Answer::Denied,
        300..=399 | 404 | 410 => Answer::Gone { status },
        _ => Answer::Error { status },
    }
}

/// The recommendation from both answers: the API that sees the zone (or, without a zone, that
/// answers), the configured one first when both do. `(recommended, ok, advice)`: `ok` when the
/// configured API is the recommended one.
pub fn verdict(
    configured: HetznerDnsApi,
    zone_id: Option<&str>,
    apis: &[ApiCheck],
) -> (Option<HetznerDnsApi>, bool, String) {
    let zone = zone_id.is_some();
    let serving: Vec<HetznerDnsApi> = apis
        .iter()
        .filter(|a| a.answer.serves(zone))
        .map(|a| a.api)
        .collect();
    let recommended = if serving.contains(&configured) {
        Some(configured)
    } else {
        serving.first().copied()
    };
    let ok = recommended == Some(configured);
    let advice = match recommended {
        Some(r) if r == configured => format!(
            "keep hetzner.dns_api = {}: it answers the token{}",
            r.name(),
            if zone { " and holds the failover zone" } else { "" }
        ),
        Some(r) => format!(
            "the {} API {} and the configured {} API does not: `azctl config set hetzner.dns_api {}`",
            r.name(),
            if zone { "holds the failover zone" } else { "answers the token" },
            configured.name(),
            r.name()
        ),
        None if zone => "neither API holds the failover zone for this token: check \
             hetzner.dns_token (a DNS Console token for legacy, a Cloud project token for cloud) \
             and hetzner.failover_zone_id"
            .into(),
        None => "neither API answers the token: check hetzner.dns_token (a DNS Console token for \
             legacy, a Cloud project token for cloud)"
            .into(),
    };
    (recommended, ok, advice)
}

/// `azctl dns check`: `GET /zones` at both APIs with the configured token, read-only.
pub async fn check(api: &Api, zone_id: Option<String>, domain: String) -> CheckDoc {
    let mut apis = Vec::new();
    for (which, provider, path) in [
        (HetznerDnsApi::Legacy, Provider::HetznerDns, "/zones"),
        (
            HetznerDnsApi::Cloud,
            Provider::HetznerCloudDns,
            "/zones?per_page=50",
        ),
    ] {
        let p = api.probe(provider, path).await;
        apis.push(ApiCheck {
            api: which,
            url: format!("{}{path}", provider.base()),
            answer: classify(&p, zone_id.as_deref(), &domain),
        });
    }
    let configured = api.cfg.hetzner.dns_api;
    let (recommended, ok, advice) = verdict(configured, zone_id.as_deref(), &apis);
    CheckDoc {
        configured,
        zone_id,
        domain,
        apis,
        recommended,
        ok,
        advice,
    }
}

/// `dns check` as text.
pub fn check_text(d: &CheckDoc) -> String {
    let mut out = format!(
        "hetzner.dns_api = {} (failover zone {}, {})\n",
        d.configured.name(),
        d.zone_id.as_deref().unwrap_or("not configured"),
        d.domain
    );
    for a in &d.apis {
        out.push_str(&format!(
            "  {:<7} {}: {}\n",
            a.api.name(),
            a.url,
            a.answer.words()
        ));
    }
    out.push_str(&format!("{}\n", d.advice));
    out
}

/// The sets of `sets` by `(name, type)`.
pub fn by_key(sets: &[RecordSet]) -> BTreeMap<(String, String), &RecordSet> {
    sets.iter()
        .map(|s| ((s.name.clone(), s.typ.clone()), s))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ctl::config::CtlConfig;
    use crate::ctl::providers::Transport;
    use std::path::Path;

    fn api(dir: &Path, dns_api: HetznerDnsApi) -> Api {
        let mut cfg = CtlConfig::default();
        cfg.hetzner.dns_api = dns_api;
        let mut api = Api::new(cfg, "trial".into(), false);
        api.transport = Transport::Fixtures {
            dir: dir.to_path_buf(),
        };
        api.reads = None;
        api
    }

    /// A recorded answer for `method path` of `provider` under `dir`.
    fn fixture(dir: &Path, provider: &str, method: &str, path: &str, body: Value) {
        let name = format!(
            "{method} {}.json",
            path.trim_start_matches('/').replace(['/', '?'], "_")
        );
        let d = dir.join(provider);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join(name), body.to_string()).unwrap();
    }

    fn set(name: &str, typ: &str, values: &[&str], ids: &[&str]) -> RecordSet {
        RecordSet {
            name: name.into(),
            typ: typ.into(),
            values: values.iter().map(|v| v.to_string()).collect(),
            ids: ids.iter().map(|v| v.to_string()).collect(),
        }
    }

    #[test]
    fn the_configured_api_picks_the_backend_and_legacy_stays_the_default_until_verified() {
        let mut cfg = CtlConfig::default();
        assert_eq!(cfg.hetzner.dns_api, HetznerDnsApi::Legacy);
        cfg.set("hetzner.dns_api", "cloud").unwrap();
        assert_eq!(cfg.hetzner.dns_api, HetznerDnsApi::Cloud);
        cfg.set("hetzner.dns_api", " Legacy ").unwrap();
        assert_eq!(cfg.hetzner.dns_api, HetznerDnsApi::Legacy);
        let e = cfg.set("hetzner.dns_api", "v2").unwrap_err().to_string();
        assert!(e.contains("legacy") && e.contains("cloud"), "{e}");
        let parsed: CtlConfig = toml::from_str("[hetzner]\ndns_api = \"cloud\"\n").unwrap();
        assert_eq!(parsed.hetzner.dns_api, HetznerDnsApi::Cloud);
        let old: CtlConfig = toml::from_str("env = \"trial\"\n").unwrap();
        assert_eq!(
            old.hetzner.dns_api,
            HetznerDnsApi::Legacy,
            "a ctl.toml from before"
        );
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            zone(&api(dir.path(), HetznerDnsApi::Cloud), "fz1").api(),
            HetznerDnsApi::Cloud
        );
        assert_eq!(
            zone(&api(dir.path(), HetznerDnsApi::Legacy), "fz1").api(),
            HetznerDnsApi::Legacy
        );
    }

    #[tokio::test]
    async fn the_legacy_api_folds_its_records_by_name_and_type_and_a_set_keeps_one_value() {
        let dir = tempfile::tempdir().unwrap();
        fixture(
            dir.path(),
            "hetzner-dns",
            "GET",
            "/records?zone_id=fz1",
            json!({"records": [
                {"id": "r1", "name": "n1", "type": "A", "value": "203.0.113.10", "zone_id": "fz1", "ttl": 86400},
                {"id": "r2", "name": "n1", "type": "A", "value": "203.0.113.99", "zone_id": "fz1", "ttl": 86400},
                {"id": "r3", "name": "n2", "type": "A", "value": "203.0.113.11", "zone_id": "fz1", "ttl": 86400},
                {"id": "r4", "name": "_acme-challenge", "type": "TXT", "value": "\"abc\"", "zone_id": "fz1", "ttl": 60}
            ]}),
        );
        fixture(
            dir.path(),
            "hetzner-dns",
            "PUT",
            "/records/r1",
            json!({"record": {"id": "r1"}}),
        );
        fixture(
            dir.path(),
            "hetzner-dns",
            "DELETE",
            "/records/r2",
            json!({}),
        );
        let api = api(dir.path(), HetznerDnsApi::Legacy);
        let z = zone(&api, "fz1");
        let sets = z.record_sets().await.unwrap();
        assert_eq!(
            sets,
            vec![
                set("_acme-challenge", "TXT", &["abc"], &["r4"]),
                set("n1", "A", &["203.0.113.10", "203.0.113.99"], &["r1", "r2"]),
                set("n2", "A", &["203.0.113.11"], &["r3"]),
            ],
            "one set per name and type, TXT values without their quotes"
        );
        let n1 = sets.iter().find(|s| s.name == "n1").unwrap();
        z.set_one("n1", "A", "203.0.113.12", 86400, Some(n1))
            .await
            .unwrap();
        let calls = api.calls();
        let put = calls
            .iter()
            .find(|c| c.method == "PUT")
            .expect("the first record is replaced");
        assert_eq!(put.path, "/records/r1");
        assert_eq!(put.provider, Provider::HetznerDns);
        let body = put.body.clone().unwrap();
        assert_eq!(
            (
                body["name"].as_str(),
                body["value"].as_str(),
                body["ttl"].as_u64()
            ),
            (Some("n1"), Some("203.0.113.12"), Some(86400))
        );
        assert!(
            calls
                .iter()
                .any(|c| c.method == "DELETE" && c.path == "/records/r2"),
            "the second value goes: the name holds one address afterwards"
        );
    }

    #[tokio::test]
    async fn the_cloud_api_lists_every_page_of_rrsets_and_creates_or_replaces_one() {
        let dir = tempfile::tempdir().unwrap();
        fixture(
            dir.path(),
            "hetzner-cloud-dns",
            "GET",
            "/zones/fz1/rrsets?per_page=50&page=1",
            json!({"rrsets": [
                {"id": "n1/A", "name": "n1", "type": "A", "ttl": 86400, "labels": {},
                 "protection": {"change": false}, "zone": 4711,
                 "records": [{"value": "203.0.113.10", "comment": ""}]}
            ], "meta": {"pagination": {"page": 1, "per_page": 50, "previous_page": null,
                "next_page": 2, "last_page": 2, "total_entries": 2}}}),
        );
        fixture(
            dir.path(),
            "hetzner-cloud-dns",
            "GET",
            "/zones/fz1/rrsets?per_page=50&page=2",
            json!({"rrsets": [
                {"id": "_acme-challenge/TXT", "name": "_acme-challenge", "type": "TXT", "ttl": 60,
                 "zone": 4711, "records": [{"value": "\"abc\""}, {"value": "\"def\""}]}
            ], "meta": {"pagination": {"page": 2, "per_page": 50, "previous_page": 1,
                "next_page": null, "last_page": 2, "total_entries": 2}}}),
        );
        fixture(
            dir.path(),
            "hetzner-cloud-dns",
            "POST",
            "/zones/fz1/rrsets",
            json!({"rrset": {"id": "n2/A"}, "action": {"id": 1, "status": "running"}}),
        );
        fixture(
            dir.path(),
            "hetzner-cloud-dns",
            "POST",
            "/zones/fz1/rrsets/n1/A/actions/set_records",
            json!({"action": {"id": 2, "status": "running"}}),
        );
        let api = api(dir.path(), HetznerDnsApi::Cloud);
        let z = zone(&api, "fz1");
        let sets = z.record_sets().await.unwrap();
        assert_eq!(
            sets,
            vec![
                set("n1", "A", &["203.0.113.10"], &[]),
                set("_acme-challenge", "TXT", &["abc", "def"], &[]),
            ],
            "both pages, TXT values without their quotes"
        );
        z.set_one("n2", "A", "203.0.113.11", 86400, None)
            .await
            .unwrap();
        let n1 = sets.first().unwrap();
        z.set_one("n1", "A", "203.0.113.12", 86400, Some(n1))
            .await
            .unwrap();
        let calls = api.calls();
        assert!(calls
            .iter()
            .all(|c| c.provider == Provider::HetznerCloudDns));
        let create = calls
            .iter()
            .find(|c| c.method == "POST" && c.path == "/zones/fz1/rrsets")
            .expect("a new name is a new RRSet");
        assert_eq!(
            create.body,
            Some(
                json!({"name": "n2", "type": "A", "ttl": 86400, "records": [{"value": "203.0.113.11"}]})
            )
        );
        let replace = calls
            .iter()
            .find(|c| c.path == "/zones/fz1/rrsets/n1/A/actions/set_records")
            .expect("a changed address replaces the RRSet's records");
        assert_eq!(
            replace.body,
            Some(json!({"records": [{"value": "203.0.113.12"}]}))
        );
    }

    #[tokio::test]
    async fn a_dns_01_value_at_the_cloud_api_is_added_to_its_rrset_in_quotes_and_removed_alone() {
        let dir = tempfile::tempdir().unwrap();
        let add = "/zones/fz1/rrsets/_acme-challenge/TXT/actions/add_records";
        let remove = "/zones/fz1/rrsets/_acme-challenge/TXT/actions/remove_records";
        fixture(
            dir.path(),
            "hetzner-cloud-dns",
            "POST",
            add,
            json!({"action": {"id": 3}}),
        );
        fixture(
            dir.path(),
            "hetzner-cloud-dns",
            "POST",
            remove,
            json!({"action": {"id": 4}}),
        );
        let api = api(dir.path(), HetznerDnsApi::Cloud);
        let z = zone(&api, "fz1");
        let handle = z.add_txt("_acme-challenge", "abc", 60).await.unwrap();
        z.remove_txt(&handle).await.unwrap();
        let calls = api.calls();
        let a = calls
            .iter()
            .find(|c| c.path == add)
            .expect("added to the RRSet");
        assert_eq!(
            a.body,
            Some(json!({"ttl": 60, "records": [{"value": "\"abc\""}]}))
        );
        let r = calls
            .iter()
            .find(|c| c.path == remove)
            .expect("removed from it");
        assert_eq!(
            r.body,
            Some(json!({"records": [{"value": "\"abc\""}]})),
            "only the value this validation added; the other one stays"
        );
        assert_eq!(unquote("\"abc\""), "abc");
        assert_eq!(unquote("abc"), "abc");
        assert_eq!(cloud_txt("abc"), "\"abc\"");
    }

    #[tokio::test]
    async fn a_dns_01_value_at_the_legacy_api_is_its_own_record_removed_by_id() {
        let dir = tempfile::tempdir().unwrap();
        fixture(
            dir.path(),
            "hetzner-dns",
            "POST",
            "/records",
            json!({"record": {"id": "hdns-7"}}),
        );
        fixture(
            dir.path(),
            "hetzner-dns",
            "DELETE",
            "/records/hdns-7",
            json!({}),
        );
        let api = api(dir.path(), HetznerDnsApi::Legacy);
        let z = zone(&api, "fz1");
        let handle = z.add_txt("_acme-challenge", "abc", 60).await.unwrap();
        assert_eq!(handle, "hdns-7");
        z.remove_txt(&handle).await.unwrap();
        let calls = api.calls();
        let post = calls.iter().find(|c| c.method == "POST").unwrap();
        assert_eq!(
            post.body,
            Some(
                json!({"zone_id": "fz1", "type": "TXT", "name": "_acme-challenge", "value": "abc", "ttl": 60})
            )
        );
        assert!(calls
            .iter()
            .any(|c| c.method == "DELETE" && c.path == "/records/hdns-7"));
    }

    #[tokio::test]
    async fn lb_sync_writes_the_failover_records_through_the_configured_api() {
        let dir = tempfile::tempdir().unwrap();
        fixture(
            dir.path(),
            "hetzner-cloud-dns",
            "GET",
            "/zones/fz1/rrsets?per_page=50&page=1",
            json!({"rrsets": [
                {"name": "n1", "type": "A", "ttl": 86400, "records": [{"value": "203.0.113.10"}]}
            ], "meta": {"pagination": {"page": 1, "next_page": null, "last_page": 1}}}),
        );
        fixture(
            dir.path(),
            "hetzner-cloud-dns",
            "POST",
            "/zones/fz1/rrsets",
            json!({"rrset": {}}),
        );
        let api = api(dir.path(), HetznerDnsApi::Cloud);
        let mut wanted = BTreeMap::new();
        wanted.insert(
            ("n1.s3-trial.azlin.io".to_string(), "A".to_string()),
            "203.0.113.10".to_string(),
        );
        wanted.insert(
            ("n2.s3-trial.azlin.io".to_string(), "A".to_string()),
            "203.0.113.11".to_string(),
        );
        let mut plan = super::super::providers::LbPlan {
            creates: vec![],
            updates: vec![],
            deletes: vec![],
        };
        super::super::providers::sync_failover_records(
            &api,
            "fz1",
            "azlin-dns-failover.com",
            "s3-trial.azlin.io",
            &wanted,
            &mut plan,
        )
        .await
        .unwrap();
        assert_eq!(
            plan.creates,
            vec!["failover A n2.azlin-dns-failover.com".to_string()]
        );
        assert!(plan.updates.is_empty(), "n1 holds its address already");
        let present = super::super::providers::failover_records_present(
            &api,
            "fz1",
            "s3-trial.azlin.io",
            &wanted,
        )
        .await
        .unwrap();
        assert_eq!(present, 1);
        assert!(api
            .calls()
            .iter()
            .all(|c| c.provider == Provider::HetznerCloudDns));
    }

    fn probe(status: Option<u16>, body: Value) -> Probe {
        Probe {
            status,
            body,
            error: status
                .is_none()
                .then(|| "dns error: no such host".to_string()),
        }
    }

    #[test]
    fn a_zones_answer_counts_the_zones_and_finds_the_failover_zone_by_id_or_name() {
        let legacy = json!({"zones": [{"id": "fz1", "name": "azlin-dns-failover.com"}, {"id": "z2", "name": "other.com"}],
            "meta": {"pagination": {"total_entries": 2}}});
        assert_eq!(
            classify(
                &probe(Some(200), legacy),
                Some("fz1"),
                "azlin-dns-failover.com"
            ),
            Answer::Answered {
                zones: 2,
                zone_found: Some(true)
            }
        );
        let cloud = json!({"zones": [{"id": 4711, "name": "azlin-dns-failover.com"}],
            "meta": {"pagination": {"total_entries": 1}}});
        assert_eq!(
            classify(
                &probe(Some(200), cloud.clone()),
                Some("4711"),
                "azlin-dns-failover.com"
            ),
            Answer::Answered {
                zones: 1,
                zone_found: Some(true)
            },
            "a numeric id"
        );
        assert_eq!(
            classify(
                &probe(Some(200), cloud.clone()),
                Some("fz1"),
                "azlin-dns-failover.com"
            ),
            Answer::Answered {
                zones: 1,
                zone_found: Some(true)
            },
            "the zone by its name: the Cloud API's ids are numbers"
        );
        assert_eq!(
            classify(&probe(Some(200), cloud), None, "elsewhere.com"),
            Answer::Answered {
                zones: 1,
                zone_found: None
            }
        );
        assert_eq!(
            classify(&probe(Some(401), json!({})), None, "x"),
            Answer::Denied
        );
        assert_eq!(
            classify(&probe(Some(410), json!({})), None, "x"),
            Answer::Gone { status: 410 }
        );
        assert_eq!(
            classify(&probe(Some(404), json!({})), None, "x"),
            Answer::Gone { status: 404 }
        );
        assert_eq!(
            classify(&probe(Some(500), json!({})), None, "x"),
            Answer::Error { status: 500 }
        );
        assert!(matches!(
            classify(&probe(None, Value::Null), None, "x"),
            Answer::Unreachable { error } if error.contains("no such host")
        ));
    }

    fn line(api: HetznerDnsApi, answer: Answer) -> ApiCheck {
        ApiCheck {
            api,
            url: String::new(),
            answer,
        }
    }

    #[test]
    fn dns_check_recommends_the_api_that_sees_the_zone_and_says_how_to_switch() {
        use HetznerDnsApi::{Cloud, Legacy};
        let sees = Answer::Answered {
            zones: 1,
            zone_found: Some(true),
        };
        let blind = Answer::Answered {
            zones: 3,
            zone_found: Some(false),
        };
        // the old API still serves the zone: keep it
        let (rec, ok, advice) = verdict(
            Legacy,
            Some("fz1"),
            &[line(Legacy, sees.clone()), line(Cloud, Answer::Denied)],
        );
        assert_eq!((rec, ok), (Some(Legacy), true), "{advice}");
        // the old API is gone, the zone lives in the Cloud API now
        let (rec, ok, advice) = verdict(
            Legacy,
            Some("fz1"),
            &[
                line(Legacy, Answer::Gone { status: 410 }),
                line(Cloud, sees.clone()),
            ],
        );
        assert_eq!((rec, ok), (Some(Cloud), false));
        assert!(
            advice.contains("azctl config set hetzner.dns_api cloud"),
            "{advice}"
        );
        // both answer, only the Cloud API holds the zone (migrated)
        let (rec, ok, _) = verdict(
            Legacy,
            Some("fz1"),
            &[line(Legacy, blind), line(Cloud, sees.clone())],
        );
        assert_eq!((rec, ok), (Some(Cloud), false));
        // configured cloud and it answers: ok
        let (rec, ok, _) = verdict(
            Cloud,
            Some("fz1"),
            &[line(Legacy, Answer::Denied), line(Cloud, sees)],
        );
        assert_eq!((rec, ok), (Some(Cloud), true));
        // no zone configured: whichever answers the token
        let any = Answer::Answered {
            zones: 0,
            zone_found: None,
        };
        let (rec, _, _) = verdict(
            Legacy,
            None,
            &[line(Legacy, Answer::Denied), line(Cloud, any)],
        );
        assert_eq!(rec, Some(Cloud));
        // neither: the token
        let none = Answer::Unreachable {
            error: "no token".into(),
        };
        let (rec, ok, advice) = verdict(
            Legacy,
            Some("fz1"),
            &[line(Legacy, Answer::Denied), line(Cloud, none)],
        );
        assert_eq!((rec, ok), (None, false));
        assert!(advice.contains("hetzner.dns_token"), "{advice}");
    }

    #[tokio::test]
    async fn dns_check_asks_both_apis_and_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        fixture(
            dir.path(),
            "hetzner-dns",
            "GET",
            "/zones",
            json!({"zones": [{"id": "fz1", "name": "azlin-dns-failover.com"}]}),
        );
        fixture(
            dir.path(),
            "hetzner-cloud-dns",
            "GET",
            "/zones?per_page=50",
            json!({"zones": [], "meta": {"pagination": {"total_entries": 0}}}),
        );
        let api = api(dir.path(), HetznerDnsApi::Legacy);
        let doc = check(&api, Some("fz1".into()), "azlin-dns-failover.com".into()).await;
        assert_eq!(doc.configured, HetznerDnsApi::Legacy);
        assert_eq!(doc.apis.len(), 2);
        assert_eq!(doc.recommended, Some(HetznerDnsApi::Legacy));
        assert!(doc.ok);
        let calls = api.calls();
        assert!(
            calls.iter().all(|c| c.method == "GET"),
            "read-only: {calls:?}"
        );
        assert!(calls
            .iter()
            .any(|c| c.provider == Provider::HetznerDns && c.path == "/zones"));
        assert!(calls
            .iter()
            .any(|c| c.provider == Provider::HetznerCloudDns && c.path == "/zones?per_page=50"));
        let text = check_text(&doc);
        assert!(text.contains("legacy") && text.contains("cloud"), "{text}");
    }
}
