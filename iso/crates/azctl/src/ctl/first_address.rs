//! `azctl map address`: the one line with which a new device finds the storage, and the records with which it finds it by a name.
//!
//! ```text
//! azlin://203.0.113.7:12611/<key of the server>?map=<name of the root key>
//! ```
//!
//! The line comes from the signed map, one for each address of each seed. Somebody pastes it into an app or scans it as a picture. The
//! app shows him who runs the storage and the short form of the root key, and he compares that with what the operator has told him
//! another way. So the operator hands out both.
//!
//! With a name (`--dns storage.example.org`) this looks whether the DNS says the same as the map. A record of a server that was taken
//! out has to go: that server still has an old list with a good signature, and a new device has no newer one to compare it with.
//!
//! Nothing here is a secret, and nothing is changed.

use azlin_proto::placement::address::{fingerprint, SeedRecord, StorageAddress, MOST_RECORDS};
use azlin_proto::placement::map::{ClusterMap, Server};
use serde::{Deserialize, Serialize};

use super::control::Ctl;
use super::{cert_setup, map, net, out};

/// What `azctl map address` was asked.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Asked {
    pub cluster: String,
    /// The name whose records are compared with the map.
    pub dns: Option<String>,
    /// The first line as a picture to scan, too.
    pub qr: bool,
}

/// One server that a new device can begin with, at one of its addresses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Line {
    /// The operator's name for the server.
    pub server: String,
    /// `azlin://...`
    pub text: String,
}

/// What a name says against what it should say.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Records {
    pub name: String,
    /// The TXT records that are not there.
    pub add: Vec<String>,
    /// The TXT records of ours that should not be there: they name no seed of the map, or an address that has no record any more
    /// ([`AddressDoc::without_record`]).
    pub remove: Vec<String>,
}

impl Records {
    #[must_use]
    pub fn are_right(&self) -> bool {
        self.add.is_empty() && self.remove.is_empty()
    }
}

/// The document of `azctl map address`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddressDoc {
    pub cluster: String,
    /// Who runs it, as the apps show it.
    pub operator: String,
    pub epoch: u64,
    /// The short form of the root key, as the apps show it.
    pub fingerprint: String,
    pub lines: Vec<Line>,
    /// The TXT records for a name of the storage, at most [`MOST_RECORDS`]. An app reads no more of them, and the DNS mixes them, so a
    /// record too many would take the place of a good one.
    pub records: Vec<String>,
    /// How many of the lines have no record because of that.
    #[serde(default)]
    pub without_record: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dns: Option<Records>,
    /// The first line as a picture, in half blocks.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub qr: Vec<String>,
}

impl AddressDoc {
    /// Whether nothing is left to do: the exit code says so.
    #[must_use]
    pub fn is_right(&self) -> bool {
        self.dns.as_ref().is_none_or(Records::are_right)
    }
}

/// The lines and the records of the published map.
///
/// # Errors
/// There is no published map, or it does not count ([`map::look`]). The DNS did not answer.
pub async fn show(ctl: &Ctl, env: &str, asked: &Asked) -> anyhow::Result<AddressDoc> {
    let Some((_, map)) = map::published(ctl, env, &asked.cluster).await? else {
        return Err(out::err(
            out::NOT_CONFIGURED,
            format!(
                "cluster {} has no published map yet: `azctl map apply` publishes the first one",
                asked.cluster
            ),
        ));
    };
    let mut doc = doc_of(&map)?;
    if let Some(name) = &asked.dns {
        let found = txt_at(&super::http::shared(), cert_setup::DOH, name).await?;
        doc.dns = Some(compare(name, &doc.records, &found));
    }
    if asked.qr {
        let first = doc.lines.first().map(|line| line.text.as_str());
        let code = first.and_then(super::qr::QrModules::of);
        doc.qr = code.map(|code| code.half_blocks()).unwrap_or_default();
    }
    Ok(doc)
}

/// The lines and the records of `map`.
///
/// # Errors
/// It names no seed: a device that has no account yet could ask nobody.
pub fn doc_of(map: &ClusterMap) -> anyhow::Result<AddressDoc> {
    let seeds: Vec<&Server> = map.seeds.iter().filter_map(|id| map.server(*id)).collect();
    let mut lines = Vec::new();
    // The number of the address beside its record: the first addresses of all servers come before the second ones, so with nine servers
    // that have two addresses each, every server has a record and two of them have one record instead of two.
    let mut records: Vec<(usize, String)> = Vec::new();
    for server in &seeds {
        for (nth, &at) in server.udp.iter().enumerate() {
            let not = |why| {
                let name = &server.name;
                out::err(out::REFUSED, format!("server {name}, {at}: {why}"))
            };
            let text = StorageAddress::new(at, server.link, map.root).map_err(not)?;
            lines.push(Line {
                server: server.name.clone(),
                text: text.to_string(),
            });
            let record = SeedRecord::new(at, server.link).map_err(not)?;
            records.push((nth, record.to_string()));
        }
    }
    records.sort_by_key(|(nth, _)| *nth);
    records.truncate(MOST_RECORDS);
    if lines.is_empty() {
        return Err(out::err(
            out::NOT_CONFIGURED,
            format!(
                "the map of cluster {} names no server that a new device may ask",
                map.cluster
            ),
        ));
    }
    Ok(AddressDoc {
        cluster: map.cluster.clone(),
        operator: map.operator.clone(),
        epoch: map.epoch,
        fingerprint: fingerprint(&map.root),
        without_record: lines.len() - records.len(),
        lines,
        records: records.into_iter().map(|(_, record)| record).collect(),
        dns: None,
        qr: Vec::new(),
    })
}

/// What has to change at `name`, which has the TXT records `found`. Records of others stay out of it.
#[must_use]
pub fn compare(name: &str, wanted: &[String], found: &[String]) -> Records {
    let add = wanted.iter().filter(|record| !found.contains(record));
    // Also one that nobody can read any more, for example with a key of an older form.
    let ours = found.iter().filter(|text| text.starts_with("azlin1 "));
    let remove = ours.filter(|text| !wanted.contains(text));
    Records {
        name: name.to_string(),
        add: add.cloned().collect(),
        remove: remove.cloned().collect(),
    }
}

/// The TXT records at `name`, by the resolver that `azctl cert setup` asks.
async fn txt_at(http: &reqwest::Client, resolver: &str, name: &str) -> anyhow::Result<Vec<String>> {
    let answer = http
        .get(resolver)
        .query(&[("name", name), ("type", "TXT")])
        .header("accept", "application/dns-json")
        .send()
        .await?
        .error_for_status()?;
    let most = azinit::util::http::ANSWER_MAX;
    let answer: serde_json::Value = azinit::util::http::json_capped(answer, most).await?;
    // 0 is an answer, 3 says that there is no such name. Everything else says nothing about the records.
    match answer["Status"].as_u64() {
        Some(0 | 3) => {}
        Some(_) | None => anyhow::bail!("the DNS did not say which records {name} has"),
    }
    let data = net::doh_answers(&answer, TXT);
    Ok(data.iter().map(|data| unquoted(data)).collect())
}

/// The type of a TXT record.
const TXT: u16 = 16;

/// A TXT record as a resolver writes it in JSON: `"azlin1 s=..." "k=..."`, each of its strings in quotes, and some write none.
fn unquoted(data: &str) -> String {
    match data.strip_prefix('"').and_then(|d| d.strip_suffix('"')) {
        Some(inside) => inside.replace("\" \"", ""),
        None => data.to_string(),
    }
}

/// The text of the command.
#[must_use]
pub fn text_of(doc: &AddressDoc) -> String {
    let mut text = format!(
        "cluster {}, run by {}: epoch {}\nroot key {}\n\n",
        doc.cluster, doc.operator, doc.epoch, doc.fingerprint
    );
    for line in &doc.lines {
        text.push_str(&format!("{}\n  {}\n", line.server, line.text));
    }
    for row in &doc.qr {
        text.push_str(&format!("  {row}\n"));
    }
    let mut list = |title: String, records: &[String]| {
        if !records.is_empty() {
            text.push_str(&format!("\n{title}\n"));
            for record in records {
                text.push_str(&format!("  {record}\n"));
            }
        }
    };
    match &doc.dns {
        None => list("TXT records for a name:".to_string(), &doc.records),
        Some(dns) if dns.are_right() => list(format!("{} is right:", dns.name), &doc.records),
        Some(dns) => {
            list(format!("Add these TXT records at {}:", dns.name), &dns.add);
            let remove = format!("Remove these TXT records at {}:", dns.name);
            list(remove, &dns.remove);
        }
    }
    if doc.without_record > 0 {
        text.push_str(&format!(
            "\nApps read {MOST_RECORDS} records of a name, so there is none for {} of the addresses above.\n",
            doc.without_record
        ));
    }
    text
}

#[cfg(test)]
#[path = "first_address_tests.rs"]
mod tests;
