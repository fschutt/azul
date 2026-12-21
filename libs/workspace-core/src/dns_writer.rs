//! One way to put the records of a domain into its zone, three implementations: Cloudflare with
//! the user's token (the app writes), Domain Connect (the provider's own page writes, the app
//! builds the link), and rows (the user copies them).
//!
//! What is written is the same list in all three: the [`Wanted`] records. What happened is the same
//! report in all three: [`WriteReport`]. A report from a writer proves nothing about DNS: after any
//! of them, [`crate::dns_records::verify`] reads the zone's own name servers, and only that check
//! turns a row green.

use serde::{Deserialize, Serialize};

use crate::{
    cloudflare::{Cloudflare, Written},
    dns_records::{checklist, mail_records, page_records, zone_text, ChecklistRow, Expected, MailSpec},
    domain_connect::{apply_url, mail_variables, page_variables, ApplyRequest, ProviderSettings, Service, SignatureOrder, UrlSigner},
    words::{Outcome, Words},
};

/// What is to be written: the records, and what Domain Connect needs to write the same thing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wanted {
    /// The zone (`example.org`).
    pub zone: String,
    pub records: Vec<Expected>,
    /// The template and its variables; `None` when no template can write this list.
    pub template: Option<(Service, Vec<(String, String)>)>,
}

impl Wanted {
    /// The mail records of `spec.domain`.
    #[must_use]
    pub fn mail(spec: &MailSpec) -> Wanted {
        Wanted { zone: spec.domain.trim().trim_end_matches('.').to_ascii_lowercase(), records: mail_records(spec), template: mail_variables(spec).ok().map(|v| (Service::MailStalwart, v)) }
    }

    /// The address records of a page (`docs.example.org`) in the zone `zone`.
    #[must_use]
    pub fn page(zone: &str, address: &str, ips: &[String]) -> Wanted {
        Wanted { zone: zone.trim().trim_end_matches('.').to_ascii_lowercase(), records: page_records(address, ips), template: page_variables(ips).ok() }
    }
}

/// Which way wrote (or did not write).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WriterKind {
    /// The app wrote through the provider's API.
    Cloudflare,
    /// The provider's page writes; the app made the link.
    DomainConnect,
    /// Nothing was written; the user copies rows.
    Rows,
    /// The app wrote through another provider's API with a key the user pasted (Porkbun, Gandi,
    /// and the others of the `providers` module).
    Provider,
}

/// What the user has to do next.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Handoff {
    /// Nothing: the app wrote.
    Nothing,
    /// Open this address in the browser: the provider shows what it will add and asks.
    OpenLink(String),
    /// Copy these rows into the provider's DNS page.
    CopyRows { rows: Vec<ChecklistRow>, zone_text: String },
}

/// What a writer did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WriteReport {
    pub kind: WriterKind,
    pub written: Written,
    pub handoff: Handoff,
    /// What the provider said besides "done" (a warning that the names of the domain are not its own).
    pub notes: Vec<Words>,
}

/// Puts records into a zone.
pub trait DnsWriter {
    /// Which way this writer writes.
    fn kind(&self) -> WriterKind;

    /// Writes `wanted`, or prepares what the user does.
    ///
    /// # Errors
    ///
    /// The way cannot be used for this list (words that say why), or the call fails.
    fn write(&self, wanted: &Wanted) -> Outcome<WriteReport>;
}

/// The app writes with the user's Cloudflare token.
pub struct CloudflareWriter<'a> {
    pub client: &'a Cloudflare<'a>,
    /// Replace records of the user that are in the way of ours (the user said so).
    pub replace_conflicts: bool,
}

impl DnsWriter for CloudflareWriter<'_> {
    fn kind(&self) -> WriterKind {
        WriterKind::Cloudflare
    }

    fn write(&self, wanted: &Wanted) -> Outcome<WriteReport> {
        let zone = self.client.find_zone(&wanted.zone)?.ok_or_else(|| Words::new("azworkspace-cf-no-zone").arg("domain", &wanted.zone))?;
        if zone.status != "active" {
            return Err(Words::new("azworkspace-cf-zone-pending").arg("domain", &wanted.zone).arg("status", &zone.status));
        }
        let written = self.client.apply(&zone.id, &wanted.records, self.replace_conflicts)?;
        Ok(WriteReport { kind: WriterKind::Cloudflare, written, handoff: Handoff::Nothing, notes: Vec::new() })
    }
}

/// The provider's own page writes: Domain Connect.
pub struct DomainConnectWriter<'a> {
    pub settings: &'a ProviderSettings,
    pub signer: Option<&'a dyn UrlSigner>,
    /// Echoed back by the provider on the redirect.
    pub state: Option<&'a str>,
    pub order: SignatureOrder,
}

impl DnsWriter for DomainConnectWriter<'_> {
    fn kind(&self) -> WriterKind {
        WriterKind::DomainConnect
    }

    fn write(&self, wanted: &Wanted) -> Outcome<WriteReport> {
        let (service, variables) = wanted.template.as_ref().ok_or_else(|| Words::new("azworkspace-dc-variables-missing").arg("what", "template"))?;
        let suffix = format!(".{}", wanted.zone);
        let host = match service {
            Service::MailStalwart => None,
            Service::PagesProxy | Service::PagesProxyTwo => wanted.records.first().and_then(|record| record.fqdn.strip_suffix(&suffix)).filter(|h| !h.is_empty()),
        };
        let request = ApplyRequest { settings: self.settings, service: *service, zone: &wanted.zone, host, variables, groups: None, state: self.state, order: self.order };
        let link = apply_url(&request, self.signer)?;
        Ok(WriteReport { kind: WriterKind::DomainConnect, written: Written::default(), handoff: Handoff::OpenLink(link), notes: Vec::new() })
    }
}

/// Nothing is written: the user gets the rows.
pub struct RowsWriter;

impl DnsWriter for RowsWriter {
    fn kind(&self) -> WriterKind {
        WriterKind::Rows
    }

    fn write(&self, wanted: &Wanted) -> Outcome<WriteReport> {
        Ok(WriteReport {
            kind: WriterKind::Rows,
            written: Written::default(),
            handoff: Handoff::CopyRows { rows: checklist(&wanted.records), zone_text: zone_text(&wanted.records) },
            notes: Vec::new(),
        })
    }
}
