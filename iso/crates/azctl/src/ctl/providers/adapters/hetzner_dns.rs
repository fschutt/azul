//! The provider type `hetzner-dns`: DNS zones at Hetzner, through either of its two APIs (the
//! type's field `api`): the DNS Console's API ([`Legacy`], `dns.hetzner.com/api/v1`, one record per
//! value, an `Auth-API-Token`) or the Cloud API's zones ([`Cloud`],
//! `api.hetzner.cloud/v1/zones/{zone}/rrsets`, one RRSet per name and type, a project token).
//! `lb sync` keeps the failover domain's node records with it, `cert issue --failover` its DNS-01
//! TXT records (acme.rs), and `azctl dns check` asks both APIs which one answers the token.
//!
//! UNVERIFIED: the Cloud API's shapes here (the `rrsets` list and its pagination, `POST
//! /zones/{z}/rrsets`, the `set_records` / `add_records` / `remove_records` actions, TXT values in
//! quotes) are written from Hetzner's documentation as best known on 2026-10-10 and were never
//! sent to the live API; `iso/fixtures/hetzner-cloud-dns/` holds the same assumed shapes. The
//! first semi-live server checks them: `azctl dns check`, then `lb sync --dry-run`.

use std::collections::BTreeMap;

use serde_json::{json, Value};

use crate::ctl::providers::adapter::{Adapter, Answer, ApiCheck, DnsCheckDoc, RecordSet, Zone};
use crate::ctl::providers::configured::{secrets_file, Configured};
use crate::ctl::providers::schema::{Capability, FieldSpec, Pager, ProviderType};
use crate::ctl::providers::{page_path, Answered, Api, Auth, Credential, Endpoint, Probe};
use azlin_proto::outcome::{Classified, Failure};

/// The type: id, label, capabilities, fields.
pub const TYPE: ProviderType = ProviderType {
    id: "hetzner-dns",
    label: "Hetzner DNS",
    help: "DNS zones at Hetzner: the failover domain's node records and the DNS-01 records of \
           its certificate, through the DNS Console's API or the Cloud API's zones (`azctl dns \
           check` says which one answers the token).",
    capabilities: &[Capability::Dns],
    pager: Pager::Meta,
    fields: &[
        FieldSpec::secret(
            "token",
            "API token",
            "A DNS Console API token for the legacy API, or a Cloud project's API token for the \
             cloud API (the project that holds the zone); stored encrypted.",
        ),
        FieldSpec::choice(
            "api",
            "API",
            &["legacy", "cloud"],
            "Which API holds the zone: legacy (dns.hetzner.com) or cloud (the Cloud API's zones, \
             where Hetzner moved DNS); `azctl dns check` asks both.",
        ),
        FieldSpec::text(
            "zone_id",
            "Failover zone",
            "The failover domain's zone: its id (the cloud API takes its name too).",
        ),
    ],
};

/// Its adapter.
pub struct Dns;

/// Which of the two APIs holds the zones (the field `api`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DnsApi {
    Legacy,
    Cloud,
}

impl DnsApi {
    /// The provider's field `api` (its default: legacy, until a live server confirms the other).
    pub fn of(p: &Configured) -> DnsApi {
        match p.field("api").as_deref().map(str::trim) {
            Some(v) if v.eq_ignore_ascii_case("cloud") => DnsApi::Cloud,
            _ => DnsApi::Legacy,
        }
    }

    /// The field's value.
    pub fn name(self) -> &'static str {
        match self {
            DnsApi::Legacy => "legacy",
            DnsApi::Cloud => "cloud",
        }
    }
}

/// The DNS Console's API with `p`'s token.
fn legacy_endpoint(p: &Configured) -> Endpoint {
    Endpoint::new(
        TYPE.id,
        "https://dns.hetzner.com/api/v1",
        Auth::Header {
            name: "Auth-API-Token".into(),
            token: Credential::Secret {
                file: secrets_file(&p.name),
                key: "token".into(),
            },
        },
    )
}

/// The Cloud API's zones with `p`'s token: the same host as the cloud servers, a fixtures
/// folder of its own.
fn cloud_endpoint(p: &Configured) -> Endpoint {
    Endpoint::new(
        "hetzner-cloud-dns",
        "https://api.hetzner.cloud/v1",
        Auth::Bearer(Credential::Secret {
            file: secrets_file(&p.name),
            key: "token".into(),
        }),
    )
}

/// The zone `zone_id` through the API `p` names.
pub fn zone<'a>(api: &'a Api, p: &Configured, zone_id: &str) -> Box<dyn Zone + 'a> {
    match DnsApi::of(p) {
        DnsApi::Legacy => Box::new(Legacy {
            api,
            ep: legacy_endpoint(p),
            zone_id: zone_id.to_string(),
        }),
        DnsApi::Cloud => Box::new(Cloud {
            api,
            ep: cloud_endpoint(p),
            zone: zone_id.to_string(),
        }),
    }
}

/// A TXT record at the legacy API (`POST /records`): the name relative to the zone, the value as
/// it is (the API quotes TXT values itself), a minute's TTL.
pub fn txt_record(zone_id: &str, name: &str, value: &str) -> Value {
    json!({"zone_id": zone_id, "type": "TXT", "name": name, "value": value, "ttl": 60})
}

/// The most pages of records one listing reads (50 RRSets a page on the Cloud API, 100 records
/// on the legacy one): a failover zone holds one record per node.
pub const MAX_PAGES: u32 = 40;

/// The Cloud API's page size for RRSets (its maximum).
pub const CLOUD_PER_PAGE: u32 = 50;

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

/// The DNS Console's API (`dns.hetzner.com/api/v1`): one record per value, `zone_id` a string.
pub struct Legacy<'a> {
    /// The provider calls (live, a stand-in, the fixtures).
    pub api: &'a Api,
    pub ep: Endpoint,
    /// The DNS Console's zone id (the provider's `zone_id`); every record call names it.
    pub zone_id: String,
}

#[async_trait::async_trait]
impl Zone for Legacy<'_> {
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
            let v = self.api.call(&self.ep, "GET", &path, None).await?;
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
            // the pages are read as every list of this type is (REVIEW28 C2-5: one owner)
            match TYPE
                .pager
                .next(&v, page)
                .map_err(|why| anyhow::anyhow!("Hetzner DNS: zone {}: {why}", self.zone_id))?
            {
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
                self.api.call(&self.ep, "PUT", &path, Some(body)).await?;
                // the name holds one value afterwards: the others go
                for id in rest.iter().filter(|id| !id.is_empty()) {
                    let path = format!("/records/{id}");
                    self.api.call(&self.ep, "DELETE", &path, None).await?;
                }
            }
            _ => {
                self.api
                    .call(&self.ep, "POST", "/records", Some(body))
                    .await?;
            }
        }
        Ok(())
    }

    async fn add_txt(&self, name: &str, value: &str, ttl: u32) -> anyhow::Result<String> {
        let mut body = txt_record(&self.zone_id, name, value);
        body["ttl"] = json!(ttl);
        let r = self
            .api
            .call(&self.ep, "POST", "/records", Some(body))
            .await?;
        r["record"]["id"]
            .as_str()
            .filter(|id| !id.is_empty())
            .map(String::from)
            .ok_or_else(|| anyhow::anyhow!("Hetzner DNS: no record id in {r}"))
    }

    async fn remove_txt(&self, handle: &str) -> anyhow::Result<()> {
        let path = format!("/records/{handle}");
        self.api.call(&self.ep, "DELETE", &path, None).await?;
        Ok(())
    }
}

/// The Cloud API's zones (`api.hetzner.cloud/v1/zones/{zone}`): one RRSet per name and type;
/// `zone` is the zone's id or its name.
pub struct Cloud<'a> {
    /// The provider calls (live, a stand-in, the fixtures).
    pub api: &'a Api,
    pub ep: Endpoint,
    /// The zone's numeric id or its name: the Cloud API takes either in the path.
    pub zone: String,
}

impl Cloud<'_> {
    fn rrset_path(&self, name: &str, typ: &str) -> String {
        format!("/zones/{}/rrsets/{name}/{typ}", self.zone)
    }
}

/// The action a Cloud API change answers with: one that says `error` fails the change (K5: it
/// was taken as done, and a record that never changed looked set).
fn action_outcome(answer: &Value, what: &str) -> anyhow::Result<()> {
    let action = &answer["action"];
    if action["status"].as_str() == Some("error") {
        let code = action["error"]["code"].as_str().unwrap_or("");
        let message = action["error"]["message"].as_str().unwrap_or("");
        anyhow::bail!("Hetzner DNS (Cloud API): {what} failed: {code} {message}");
    }
    Ok(())
}

/// How long a Cloud API change's `running` action is asked for its end.
const ACTION_WAIT_SECS: u64 = 60;

impl Cloud<'_> {
    /// The change's action until it ended: `success` is done, `error` fails the change, and one
    /// still running after [`ACTION_WAIT_SECS`] fails it too (TESTREVIEW27 hetzner_dns.rs:672: a
    /// `running` action was taken as done and never asked again, so one that ended in `error`
    /// was invisible). It is asked at `GET /zones/actions/{id}` (UNVERIFIED, see the module doc).
    async fn action_done(&self, answer: &Value, what: &str) -> anyhow::Result<()> {
        action_outcome(answer, what)?;
        let action = &answer["action"];
        let Some(id) = action["id"].as_u64() else {
            // no action: the change answered as done
            return Ok(());
        };
        let mut status = action["status"].as_str().unwrap_or("running").to_string();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(ACTION_WAIT_SECS);
        loop {
            if status == "success" {
                return Ok(());
            }
            anyhow::ensure!(
                std::time::Instant::now() < deadline,
                "Hetzner DNS (Cloud API): {what}: action {id} is still {status} after {ACTION_WAIT_SECS} s"
            );
            let v = self
                .api
                .call(&self.ep, "GET", &format!("/zones/actions/{id}"), None)
                .await?;
            action_outcome(&v, what)?;
            status = v["action"]["status"].as_str().unwrap_or("").to_string();
            if status != "success" {
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            }
        }
    }
}

#[async_trait::async_trait]
impl Zone for Cloud<'_> {
    async fn record_sets(&self) -> anyhow::Result<Vec<RecordSet>> {
        let mut out = Vec::new();
        let mut page = 1u32;
        loop {
            let path = format!(
                "/zones/{}/rrsets?per_page={CLOUD_PER_PAGE}&page={page}",
                self.zone
            );
            let v = self.api.call(&self.ep, "GET", &path, None).await?;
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
            match TYPE.pager.next(&v, page).map_err(|why| {
                anyhow::anyhow!("Hetzner DNS (Cloud API): zone {}: {why}", self.zone)
            })? {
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
                let r = self.api.call(&self.ep, "POST", &path, Some(body)).await?;
                self.action_done(&r, &format!("setting {name} {typ}"))
                    .await?;
            }
            None => {
                let path = format!("/zones/{}/rrsets", self.zone);
                let body =
                    json!({"name": name, "type": typ, "ttl": ttl, "records": [{"value": value}]});
                let r = self.api.call(&self.ep, "POST", &path, Some(body)).await?;
                self.action_done(&r, &format!("creating {name} {typ}"))
                    .await?;
            }
        }
        Ok(())
    }

    async fn add_txt(&self, name: &str, value: &str, ttl: u32) -> anyhow::Result<String> {
        // add_records makes the RRSet when there is none (UNVERIFIED, see the module doc)
        let path = format!("{}/actions/add_records", self.rrset_path(name, "TXT"));
        let body = json!({"ttl": ttl, "records": [{"value": cloud_txt(value)}]});
        let r = self.api.call(&self.ep, "POST", &path, Some(body)).await?;
        self.action_done(&r, &format!("adding a TXT value to {name}"))
            .await?;
        // the handle names the RRSet and the value: removing it leaves any other value there
        Ok(serde_json::to_string(&[name, value])?)
    }

    async fn remove_txt(&self, handle: &str) -> anyhow::Result<()> {
        let [name, value]: [String; 2] = serde_json::from_str(handle)
            .map_err(|e| anyhow::anyhow!("not a TXT handle of the Cloud API ({e}): {handle}"))?;
        let path = format!("{}/actions/remove_records", self.rrset_path(&name, "TXT"));
        let body = json!({"records": [{"value": cloud_txt(&value)}]});
        let r = self.api.call(&self.ep, "POST", &path, Some(body)).await?;
        self.action_done(&r, &format!("removing a TXT value from {name}"))
            .await
    }
}

// ---- `azctl dns check` -----------------------------------------------------------------------

/// The zones a `GET /zones` answer lists.
fn zones_of(body: &Value) -> &[Value] {
    body["zones"].as_array().map(Vec::as_slice).unwrap_or(&[])
}

/// Whether one of `zones` is the failover zone: its id is `id` (a string or a number), or its name
/// is `id` or `domain`.
fn holds_zone(zones: &[Value], id: &str, domain: &str) -> bool {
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
            let zones = zones_of(&p.body);
            let total = p.body["meta"]["pagination"]["total_entries"]
                .as_u64()
                .unwrap_or(zones.len() as u64);
            let zone_found = zone_id.map(|id| holds_zone(zones, id, domain));
            Answer::Answered {
                zones: total,
                zone_found,
            }
        }
        s if Answered(s).failure() == Failure::Denied => Answer::Denied,
        300..=399 | 404 | 410 => Answer::Gone { status },
        _ => Answer::Error { status },
    }
}

/// The recommendation from both answers: the API that sees the zone (or, without a zone, that
/// answers), the configured one first when both do. `(recommended, ok, advice)`: `ok` when the
/// configured API is the recommended one; the advice names provider `name`'s command.
pub fn verdict(
    name: &str,
    configured: DnsApi,
    zone_id: Option<&str>,
    apis: &[(DnsApi, Answer)],
) -> (Option<DnsApi>, bool, String) {
    let zone = zone_id.is_some();
    let serving: Vec<DnsApi> = apis
        .iter()
        .filter(|(_, a)| a.serves(zone))
        .map(|(api, _)| *api)
        .collect();
    let recommended = if serving.contains(&configured) {
        Some(configured)
    } else {
        serving.first().copied()
    };
    let ok = recommended == Some(configured);
    let advice = match recommended {
        Some(r) if r == configured => format!(
            "keep api = {}: it answers the token{}",
            r.name(),
            if zone { " and holds the failover zone" } else { "" }
        ),
        Some(r) => format!(
            "the {} API {} and the configured {} API does not: `azctl providers set {name} --set api={}`",
            r.name(),
            if zone { "holds the failover zone" } else { "answers the token" },
            configured.name(),
            r.name()
        ),
        None if zone => format!(
            "neither API holds the failover zone for this token: check {name}'s token (a DNS \
             Console token for legacy, a Cloud project token for cloud) and its zone_id"
        ),
        None => format!(
            "neither API answers the token: check {name}'s token (a DNS Console token for \
             legacy, a Cloud project token for cloud)"
        ),
    };
    (recommended, ok, advice)
}

/// Whether a probe got an answer of the 2xx kind.
fn answered(p: &Probe) -> bool {
    p.status.is_some_and(|s| (200..300).contains(&s))
}

/// The zone probe at `path` of one API, read on to the page that holds the failover zone
/// (REVIEW28 X-AR4-19): a zone on page 2 of an account's zones is held, not "not found". Without
/// a zone to look for the first page is the answer (does the token work), and so it is when the
/// zone shows on it. A page that does not answer is the probe's answer (its status or its error),
/// never a shorter list, and a list of more than [`MAX_PAGES`] pages is an error.
async fn probe_zones(
    api: &Api,
    ep: &Endpoint,
    path: &str,
    zone_id: Option<&str>,
    domain: &str,
) -> Probe {
    let mut probe = api.probe(ep, path).await;
    let Some(id) = zone_id else {
        return probe;
    };
    if !answered(&probe) {
        return probe;
    }
    let mut zones = zones_of(&probe.body).to_vec();
    // the page last read: it names the one after it
    let mut at = probe.body.clone();
    let mut page = 1u32;
    while !holds_zone(&zones, id, domain) {
        let next = match TYPE.pager.next(&at, page) {
            Ok(None) => break,
            Ok(Some(n)) if n <= MAX_PAGES => n,
            Ok(Some(_)) => {
                return Probe {
                    status: None,
                    body: Value::Null,
                    error: Some(format!("the zone list has more than {MAX_PAGES} pages")),
                }
            }
            Err(why) => {
                return Probe {
                    status: None,
                    body: Value::Null,
                    error: Some(why),
                }
            }
        };
        let more = api.probe(ep, &page_path(path, next)).await;
        if !answered(&more) {
            return more;
        }
        zones.extend(zones_of(&more.body).iter().cloned());
        at = more.body;
        page = next;
    }
    probe.body["zones"] = Value::Array(zones);
    probe
}

/// `azctl dns check`: `GET /zones` at both APIs with `p`'s token, read-only.
pub async fn check(api: &Api, p: &Configured, zone_id: Option<&str>, domain: &str) -> DnsCheckDoc {
    let mut answers = Vec::new();
    let mut apis = Vec::new();
    for (which, ep, path) in [
        (DnsApi::Legacy, legacy_endpoint(p), "/zones"),
        (DnsApi::Cloud, cloud_endpoint(p), "/zones?per_page=50"),
    ] {
        let probe = probe_zones(api, &ep, path, zone_id, domain).await;
        let answer = classify(&probe, zone_id, domain);
        answers.push((which, answer.clone()));
        apis.push(ApiCheck {
            api: which.name().to_string(),
            url: format!("{}{path}", ep.base),
            answer,
        });
    }
    let configured = DnsApi::of(p);
    let (recommended, ok, advice) = verdict(&p.name, configured, zone_id, &answers);
    DnsCheckDoc {
        provider: p.name.clone(),
        kind: TYPE.id.to_string(),
        field: "api".to_string(),
        configured: configured.name().to_string(),
        zone_id: zone_id.map(String::from),
        domain: domain.to_string(),
        apis,
        recommended: recommended.map(|r| r.name().to_string()),
        ok,
        advice,
    }
}

#[async_trait::async_trait]
impl Adapter for Dns {
    fn zone<'a>(&self, api: &'a Api, p: &Configured, zone_id: &str) -> Option<Box<dyn Zone + 'a>> {
        Some(zone(api, p, zone_id))
    }

    async fn dns_check(
        &self,
        api: &Api,
        p: &Configured,
        zone_id: Option<&str>,
        domain: &str,
    ) -> Option<DnsCheckDoc> {
        Some(check(api, p, zone_id, domain).await)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ctl::config::CtlConfig;
    use crate::ctl::providers::{configured, ProviderConfig, Transport};
    use std::path::Path;

    /// The provider `dns1` of type hetzner-dns with `api`.
    fn provider(api: DnsApi) -> (CtlConfig, Configured) {
        let mut cfg = CtlConfig::default();
        cfg.envs
            .entry("trial".into())
            .or_default()
            .providers
            .insert(
                "dns1".into(),
                ProviderConfig {
                    kind: TYPE.id.into(),
                    fields: BTreeMap::from([
                        ("api".to_string(), api.name().to_string()),
                        ("zone_id".to_string(), "fz1".to_string()),
                    ]),
                },
            );
        let p = configured::named(&cfg, "trial", "dns1").unwrap();
        (cfg, p)
    }

    fn api(dir: &Path, dns_api: DnsApi) -> (Api, Configured) {
        let (cfg, p) = provider(dns_api);
        let mut api = Api::new(cfg, "trial".into(), false);
        api.transport = Transport::Fixtures {
            dir: dir.to_path_buf(),
        };
        api.reads = None;
        (api, p)
    }

    /// A recorded answer for `method path` of the endpoint folder `dir_name` under `dir`.
    fn fixture(dir: &Path, dir_name: &str, method: &str, path: &str, body: Value) {
        let name = format!(
            "{method} {}.json",
            path.trim_start_matches('/').replace(['/', '?'], "_")
        );
        let d = dir.join(dir_name);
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
    fn the_field_api_picks_the_backend_and_legacy_stays_the_default_until_verified() {
        let (_, p) = provider(DnsApi::Cloud);
        assert_eq!(DnsApi::of(&p), DnsApi::Cloud);
        let (_, mut p) = provider(DnsApi::Legacy);
        assert_eq!(DnsApi::of(&p), DnsApi::Legacy);
        p.fields.remove("api");
        assert_eq!(DnsApi::of(&p), DnsApi::Legacy, "the field's default");
        assert_eq!(TYPE.field("api").and_then(|f| f.default), Some("legacy"));
        assert!(TYPE.field("api").unwrap().check("v2").is_err());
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
        let (api, p) = api(dir.path(), DnsApi::Legacy);
        let z = zone(&api, &p, "fz1");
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
        assert_eq!(put.dir, "hetzner-dns");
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
        for id in [1, 2] {
            action_ends(dir.path(), id, "success");
        }
        let (api, p) = api(dir.path(), DnsApi::Cloud);
        let z = zone(&api, &p, "fz1");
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
        assert!(calls.iter().all(|c| c.dir == "hetzner-cloud-dns"));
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

    /// K5 (TESTREVIEW27 hetzner_dns.rs:655): a Cloud API change whose action answers `error`
    /// fails the change. Before the fix every action was taken as done, so a record that never
    /// changed looked set. (An action still `running` is taken as accepted: see `action_outcome`.)
    #[tokio::test]
    async fn a_dns_action_that_ends_in_error_fails_the_change() {
        let dir = tempfile::tempdir().unwrap();
        fixture(
            dir.path(),
            "hetzner-cloud-dns",
            "POST",
            "/zones/fz1/rrsets/n1/A/actions/set_records",
            json!({"action": {"id": 5, "status": "error",
                   "error": {"code": "rrset_protected", "message": "the RRSet is protected"}}}),
        );
        fixture(
            dir.path(),
            "hetzner-cloud-dns",
            "POST",
            "/zones/fz1/rrsets",
            json!({"rrset": {"id": "n2/A"}, "action": {"id": 6, "status": "running"}}),
        );
        // TESTREVIEW27 hetzner_dns.rs:672: a running action is asked until it ended
        action_ends(dir.path(), 6, "success");
        let (api, p) = api(dir.path(), DnsApi::Cloud);
        let z = zone(&api, &p, "fz1");
        let n1 = set("n1", "A", &["203.0.113.10"], &[]);
        let r = z.set_one("n1", "A", "203.0.113.12", 86400, Some(&n1)).await;
        let e = r.expect_err("K5: an action that ended in error was taken as done");
        assert!(e.to_string().contains("rrset_protected"), "{e:#}");
        assert!(
            api.calls()
                .iter()
                .any(|c| c.path == "/zones/fz1/rrsets/n1/A/actions/set_records"),
            "setup: the change was sent (the fault fired)"
        );
        z.set_one("n2", "A", "203.0.113.11", 86400, None)
            .await
            .expect("a running action that ends in success is done");
        assert!(
            api.calls()
                .iter()
                .any(|c| c.method == "GET" && c.path == "/zones/actions/6"),
            "the running action was asked for its end"
        );
    }

    /// TESTREVIEW27 hetzner_dns.rs:672 (a_dns_action_that_ends_in_error_fails_the_change, its
    /// open half): the change answers `running`, and the action ends in `error` afterwards - the
    /// change fails with the action's error, never "done".
    #[tokio::test]
    async fn a_running_dns_action_that_ends_in_error_fails_the_change() {
        let dir = tempfile::tempdir().unwrap();
        fixture(
            dir.path(),
            "hetzner-cloud-dns",
            "POST",
            "/zones/fz1/rrsets",
            json!({"rrset": {"id": "n2/A"}, "action": {"id": 7, "status": "running"}}),
        );
        fixture(
            dir.path(),
            "hetzner-cloud-dns",
            "GET",
            "/zones/actions/7",
            json!({"action": {"id": 7, "status": "error",
                   "error": {"code": "invalid_input", "message": "the record is invalid"}}}),
        );
        let (api, p) = api(dir.path(), DnsApi::Cloud);
        let z = zone(&api, &p, "fz1");
        let e = z
            .set_one("n2", "A", "203.0.113.11", 86400, None)
            .await
            .expect_err("a running action that ended in error was taken as done");
        assert!(e.to_string().contains("invalid_input"), "{e:#}");
    }

    /// The answer of `GET /zones/actions/{id}`: the action ended with `status`.
    fn action_ends(dir: &Path, id: u64, status: &str) {
        fixture(
            dir,
            "hetzner-cloud-dns",
            "GET",
            &format!("/zones/actions/{id}"),
            json!({"action": {"id": id, "status": status, "error": null}}),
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
        for id in [3, 4] {
            action_ends(dir.path(), id, "success");
        }
        let (api, p) = api(dir.path(), DnsApi::Cloud);
        let z = zone(&api, &p, "fz1");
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
        let (api, p) = api(dir.path(), DnsApi::Legacy);
        let z = zone(&api, &p, "fz1");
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
        assert_eq!(
            txt_record("fz1", "_acme-challenge", "abc")["name"],
            "_acme-challenge",
            "the name relative to its zone"
        );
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
        let (api, p) = api(dir.path(), DnsApi::Cloud);
        let mut wanted = BTreeMap::new();
        wanted.insert(
            ("n1.s3-trial.azlin.io".to_string(), "A".to_string()),
            "203.0.113.10".to_string(),
        );
        wanted.insert(
            ("n2.s3-trial.azlin.io".to_string(), "A".to_string()),
            "203.0.113.11".to_string(),
        );
        let mut plan = crate::ctl::providers::LbPlan {
            creates: vec![],
            updates: vec![],
            deletes: vec![],
        };
        crate::ctl::providers::sync_failover_records(
            &api,
            &p,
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
        let present = crate::ctl::providers::failover_records_present(
            &api,
            &p,
            "fz1",
            "s3-trial.azlin.io",
            &wanted,
        )
        .await
        .unwrap();
        assert_eq!(present, 1);
        assert!(api.calls().iter().all(|c| c.dir == "hetzner-cloud-dns"));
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

    #[test]
    fn dns_check_recommends_the_api_that_sees_the_zone_and_says_how_to_switch() {
        use DnsApi::{Cloud, Legacy};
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
            "dns1",
            Legacy,
            Some("fz1"),
            &[(Legacy, sees.clone()), (Cloud, Answer::Denied)],
        );
        assert_eq!((rec, ok), (Some(Legacy), true), "{advice}");
        // the old API is gone, the zone lives in the Cloud API now
        let (rec, ok, advice) = verdict(
            "dns1",
            Legacy,
            Some("fz1"),
            &[
                (Legacy, Answer::Gone { status: 410 }),
                (Cloud, sees.clone()),
            ],
        );
        assert_eq!((rec, ok), (Some(Cloud), false));
        assert!(
            advice.contains("azctl providers set dns1 --set api=cloud"),
            "{advice}"
        );
        // both answer, only the Cloud API holds the zone (migrated)
        let (rec, ok, _) = verdict(
            "dns1",
            Legacy,
            Some("fz1"),
            &[(Legacy, blind), (Cloud, sees.clone())],
        );
        assert_eq!((rec, ok), (Some(Cloud), false));
        // configured cloud and it answers: ok
        let (rec, ok, _) = verdict(
            "dns1",
            Cloud,
            Some("fz1"),
            &[(Legacy, Answer::Denied), (Cloud, sees)],
        );
        assert_eq!((rec, ok), (Some(Cloud), true));
        // no zone configured: whichever answers the token
        let any = Answer::Answered {
            zones: 0,
            zone_found: None,
        };
        let (rec, _, _) = verdict(
            "dns1",
            Legacy,
            None,
            &[(Legacy, Answer::Denied), (Cloud, any)],
        );
        assert_eq!(rec, Some(Cloud));
        // neither: the token
        let none = Answer::Unreachable {
            error: "no token".into(),
        };
        let (rec, ok, advice) = verdict(
            "dns1",
            Legacy,
            Some("fz1"),
            &[(Legacy, Answer::Denied), (Cloud, none)],
        );
        assert_eq!((rec, ok), (None, false));
        assert!(advice.contains("dns1's token"), "{advice}");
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
        let (api, p) = api(dir.path(), DnsApi::Legacy);
        let doc = check(&api, &p, Some("fz1"), "azlin-dns-failover.com").await;
        assert_eq!(doc.configured, "legacy");
        assert_eq!(doc.field, "api");
        assert_eq!(doc.apis.len(), 2);
        assert_eq!(doc.recommended.as_deref(), Some("legacy"));
        assert!(doc.ok);
        let calls = api.calls();
        assert!(
            calls.iter().all(|c| c.method == "GET"),
            "read-only: {calls:?}"
        );
        assert!(calls
            .iter()
            .any(|c| c.dir == "hetzner-dns" && c.path == "/zones"));
        assert!(calls
            .iter()
            .any(|c| c.dir == "hetzner-cloud-dns" && c.path == "/zones?per_page=50"));
        let text = crate::ctl::providers::adapter::check_text(&doc);
        assert!(text.contains("legacy") && text.contains("cloud"), "{text}");
    }

    /// A page of the legacy API's zones: `zones`, the page it is, the one after it (null: last).
    fn zones_page(zones: Value, page: u64, next: Value) -> Value {
        json!({"zones": zones, "meta": {"pagination": {"page": page, "per_page": 1,
            "next_page": next, "last_page": 2, "total_entries": 2}}})
    }

    /// REVIEW28 X-AR4-19: the failover zone is the account's second zone. `dns check` read the first
    /// page only and said "neither API holds the failover zone"; it now reads on to the page that
    /// holds it, asks for no page after that, and still writes nothing.
    #[tokio::test]
    async fn x_ar4_19_dns_check_finds_a_zone_on_the_second_page() {
        let dir = tempfile::tempdir().unwrap();
        fixture(
            dir.path(),
            "hetzner-dns",
            "GET",
            "/zones",
            zones_page(json!([{"id": "z0", "name": "other.com"}]), 1, json!(2)),
        );
        fixture(
            dir.path(),
            "hetzner-dns",
            "GET",
            "/zones?page=2",
            zones_page(
                json!([{"id": "fz1", "name": "azlin-dns-failover.com"}]),
                2,
                Value::Null,
            ),
        );
        fixture(
            dir.path(),
            "hetzner-cloud-dns",
            "GET",
            "/zones?per_page=50",
            json!({"zones": [], "meta": {"pagination": {"total_entries": 0}}}),
        );
        let (api, p) = api(dir.path(), DnsApi::Legacy);
        let doc = check(&api, &p, Some("fz1"), "azlin-dns-failover.com").await;
        assert_eq!(doc.recommended.as_deref(), Some("legacy"), "{doc:?}");
        assert!(doc.ok, "{doc:?}");
        assert_eq!(
            doc.apis[0].answer,
            Answer::Answered {
                zones: 2,
                zone_found: Some(true)
            }
        );
        let asked: Vec<String> = api
            .calls()
            .iter()
            .filter(|c| c.dir == "hetzner-dns")
            .map(|c| c.path.clone())
            .collect();
        assert_eq!(asked, ["/zones", "/zones?page=2"], "no third page");
        assert!(api.calls().iter().all(|c| c.method == "GET"));
    }

    /// REVIEW28 X-AR4-19: a page that cannot be read is the answer ("unreachable"), never a shorter
    /// list that reads as "the zone is not there".
    #[tokio::test]
    async fn x_ar4_19_a_zone_page_that_cannot_be_read_is_not_a_zone_that_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        fixture(
            dir.path(),
            "hetzner-dns",
            "GET",
            "/zones",
            zones_page(json!([{"id": "z0", "name": "other.com"}]), 1, json!(2)),
        );
        // no recording for page 2
        let (api, p) = api(dir.path(), DnsApi::Legacy);
        let probe = probe_zones(
            &api,
            &legacy_endpoint(&p),
            "/zones",
            Some("fz1"),
            "azlin-dns-failover.com",
        )
        .await;
        assert_eq!(probe.status, None, "{probe:?}");
        assert!(
            probe.error.as_deref().is_some_and(|e| e.contains("page=2")),
            "{probe:?}"
        );
        assert!(matches!(
            classify(&probe, Some("fz1"), "azlin-dns-failover.com"),
            Answer::Unreachable { .. }
        ));
    }
}
