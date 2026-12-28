//! What a new server can reach and what it takes to open a port: per provider, as data. One row
//! per provider, and every fact in a row carries its own source: the page it was read on, the day,
//! and whether it was read there at all. A fact that could not be read is marked, never guessed.
//!
//! Three things use the rows:
//!
//! - the list of "Add server" ([`super::lights`]): an "inbound" and an "outbound" light per vendor
//!   and per role of the server;
//! - the Email section: how to get port 25 opened, the page to open, what the provider asks for,
//!   and a ticket text that is ready to send ([`ticket`]);
//! - the check of a server that exists: a measured result replaces the provider's claim.
//!
//! Nothing here makes a call and nothing here holds a secret. A ticket API is only described
//! ([`TicketApi`]): the screen that offers "send this for me" shows the text first, asks for a
//! token of its own and sends only after an explicit press.
//!
//! The rows were read on 2026-12-09 ([`READ_ON`]). The briefs
//! `briefs/vm_providers_signup_2026-12-09.md` and `briefs/azworkspace_vm_ordering_2026-12-09.md`
//! list the pages. A fact marked `Search` is the summary of a web search, `Memory` is remembered
//! and not confirmed, `NotFound` means the pages were read and say nothing about it.

use super::{address::parse_server_address, api::reverse_name};
use crate::{
    limits::{cap_text, Limits},
    words::{Outcome, Words},
};

/// The day the rows were read.
pub const READ_ON: &str = "2026-12-09";

/// How a fact is known.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Basis {
    /// Read on the page of the source.
    Page,
    /// Only the summary of a web search of that page.
    Search,
    /// Remembered, not confirmed on a page.
    Memory,
    /// The pages were read and say nothing about it. With a value of `Reach::Unknown` that is all
    /// there is to say. With any other value it is what holds when nothing closes the path (a port
    /// that no page lists as filtered), and it is shown as unverified. The cite may name the page
    /// that was read.
    NotFound,
}

/// Where a fact comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cite {
    pub basis: Basis,
    /// The page (https), or empty when there is none.
    pub url: &'static str,
    /// The day it was read.
    pub read: &'static str,
}

impl Cite {
    /// Whether the fact was read on a page. Every other basis is unverified and is shown so.
    #[must_use]
    pub const fn verified(&self) -> bool {
        matches!(self.basis, Basis::Page)
    }
}

/// A fact and its source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sourced<T> {
    pub value: T,
    pub cite: Cite,
}

const fn page(url: &'static str) -> Cite {
    Cite { basis: Basis::Page, url, read: READ_ON }
}

const fn search(url: &'static str) -> Cite {
    Cite { basis: Basis::Search, url, read: READ_ON }
}

const fn memory(url: &'static str) -> Cite {
    Cite { basis: Basis::Memory, url, read: READ_ON }
}

const NOT_FOUND: Cite = Cite { basis: Basis::NotFound, url: "", read: READ_ON };

/// The firewall policies of a server in the panel of netcup, seen on 2026-12-28: "netcup Mail block" drops outgoing TCP to 25, 465 and
/// 587. ("netcup Ping allow" beside it is for ping only.)
const PANEL_NETCUP: Cite = Cite { basis: Basis::Page, url: "https://www.servercontrolpanel.de/", read: "2026-12-28" };

/// The page that lists what is filtered and does not list this.
const fn silent(url: &'static str) -> Cite {
    Cite { basis: Basis::NotFound, url, read: READ_ON }
}

const fn src<T>(value: T, cite: Cite) -> Sourced<T> {
    Sourced { value, cite }
}

/// What a new server can do on one path of the network.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    /// Open now.
    Open,
    /// Closed at first, and the customer or the provider can open it (a rule, a form, a month).
    ClosedAtFirst,
    /// Closed, and the provider does not open it.
    Blocked,
    /// Open to an authenticated relay of another company only.
    RelayOnly,
    /// Open, but capped so low that a mail server cannot work.
    Capped,
    /// The provider's own pages disagree.
    Disputed,
    /// Not known.
    Unknown,
}

impl Reach {
    /// The words key of the state.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Reach::Open => "azworkspace-vm-reach-open",
            Reach::ClosedAtFirst => "azworkspace-vm-reach-closed-at-first",
            Reach::Blocked => "azworkspace-vm-reach-blocked",
            Reach::RelayOnly => "azworkspace-vm-reach-relay-only",
            Reach::Capped => "azworkspace-vm-reach-capped",
            Reach::Disputed => "azworkspace-vm-reach-disputed",
            Reach::Unknown => "azworkspace-vm-reach-unknown",
        }
    }
}

/// One path of the network that a role needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    /// SSH into the server (TCP 22).
    InSsh,
    /// Web into the server (TCP 80 and 443).
    InWeb,
    /// Mail into the server (TCP 25).
    InSmtp,
    /// HTTPS out of the server (TCP 443).
    OutHttps,
    /// Mail out of the server (TCP 25).
    OutSmtp,
    /// Mail submission out to a relay (TCP 587).
    Out587,
    /// Mail submission out to a relay (TCP 465).
    Out465,
}

impl Channel {
    /// The words key that names the path.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Channel::InSsh => "azworkspace-vm-chan-in-ssh",
            Channel::InWeb => "azworkspace-vm-chan-in-web",
            Channel::InSmtp => "azworkspace-vm-chan-in-smtp",
            Channel::OutHttps => "azworkspace-vm-chan-out-https",
            Channel::OutSmtp => "azworkspace-vm-chan-out-smtp",
            Channel::Out587 => "azworkspace-vm-chan-out-587",
            Channel::Out465 => "azworkspace-vm-chan-out-465",
        }
    }
}

/// How a closed port is opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnblockWay {
    /// A request to the support of the provider (a ticket or a form).
    Ticket,
    /// A month of service and a paid first invoice, then a request.
    WaitThenRequest,
    /// A check box in the panel, after the identity check.
    CheckboxAfterIdentity,
    /// The customer removes a rule of the provider's firewall in the panel: what the rule is called there, and the button.
    PanelRule { rule: &'static str, button: &'static str },
    /// A call to the customer service.
    Phone,
    /// The provider does not open it.
    NotAtAll,
    /// Nothing to open: the port is open.
    NotNeeded,
    /// Not known.
    Unknown,
}

impl UnblockWay {
    /// The words key of the way, with the provider name as the argument `provider`.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            UnblockWay::Ticket => "azworkspace-vm-way-ticket",
            UnblockWay::WaitThenRequest => "azworkspace-vm-way-wait-then-request",
            UnblockWay::CheckboxAfterIdentity => "azworkspace-vm-way-checkbox",
            UnblockWay::PanelRule { .. } => "azworkspace-vm-way-panel-rule",
            UnblockWay::Phone => "azworkspace-vm-way-phone",
            UnblockWay::NotAtAll => "azworkspace-vm-way-not-at-all",
            UnblockWay::NotNeeded => "azworkspace-vm-way-not-needed",
            UnblockWay::Unknown => "azworkspace-vm-way-unknown",
        }
    }

    /// The sentence, with the names the panel of `provider` uses.
    #[must_use]
    pub fn words(self, provider: &str) -> Words {
        let words = Words::new(self.key()).arg("provider", provider);
        match self {
            UnblockWay::PanelRule { rule, button } => words.arg("rule", rule).arg("button", button),
            UnblockWay::Ticket | UnblockWay::WaitThenRequest | UnblockWay::CheckboxAfterIdentity | UnblockWay::Phone | UnblockWay::NotAtAll | UnblockWay::NotNeeded | UnblockWay::Unknown => words,
        }
    }

    /// Whether the customer opens the port in the control panel. Otherwise the customer writes to the provider.
    #[must_use]
    pub const fn by_customer(self) -> bool {
        matches!(self, UnblockWay::PanelRule { .. } | UnblockWay::CheckboxAfterIdentity)
    }

    /// Whether a written request is part of the way.
    #[must_use]
    pub const fn has_ticket(self) -> bool {
        matches!(self, UnblockWay::Ticket | UnblockWay::WaitThenRequest | UnblockWay::Unknown)
    }
}

/// How long it usually takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wait {
    /// No page says.
    Unstated,
    /// Done at once.
    Instant,
    /// Up to this many hours.
    UpToHours(u32),
    /// Up to this many days.
    UpToDays(u32),
    /// A month of service and a paid first invoice come first.
    MonthThenRequest,
}

impl Wait {
    /// The words of the wait.
    #[must_use]
    pub fn words(self) -> Words {
        match self {
            Wait::Unstated => Words::new("azworkspace-vm-wait-unstated"),
            Wait::Instant => Words::new("azworkspace-vm-wait-instant"),
            Wait::UpToHours(hours) => Words::new("azworkspace-vm-wait-hours").arg("hours", hours),
            Wait::UpToDays(days) => Words::new("azworkspace-vm-wait-days").arg("days", days),
            Wait::MonthThenRequest => Words::new("azworkspace-vm-wait-month"),
        }
    }
}

/// What a provider wants to see in the request or before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    /// What the mail is for.
    UseCase,
    /// The domain names the mail is sent from.
    DomainNames,
    /// SPF, DKIM and DMARC set up for the domain.
    SpfDkimDmarc,
    /// An SPF record for the domain.
    Spf,
    /// A reverse DNS name that matches the host name.
    ReverseDns,
    /// How much mail is expected.
    Volume,
    /// The first and the last name of the customer.
    ContactName,
    /// A proof of identity.
    IdentityProof,
    /// A proof of the payment method.
    PaymentProof,
    /// The first invoice paid.
    PaidInvoice,
    /// A month of service first.
    AccountAge,
}

impl Ask {
    /// The words key of the request.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Ask::UseCase => "azworkspace-vm-ask-use-case",
            Ask::DomainNames => "azworkspace-vm-ask-domains",
            Ask::SpfDkimDmarc => "azworkspace-vm-ask-spf-dkim-dmarc",
            Ask::Spf => "azworkspace-vm-ask-spf",
            Ask::ReverseDns => "azworkspace-vm-ask-reverse-dns",
            Ask::Volume => "azworkspace-vm-ask-volume",
            Ask::ContactName => "azworkspace-vm-ask-name",
            Ask::IdentityProof => "azworkspace-vm-ask-identity",
            Ask::PaymentProof => "azworkspace-vm-ask-payment",
            Ask::PaidInvoice => "azworkspace-vm-ask-paid-invoice",
            Ask::AccountAge => "azworkspace-vm-ask-account-age",
        }
    }
}

/// How a ticket call is authenticated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TicketAuth {
    /// `Authorization: Bearer <token>`.
    Bearer,
    /// A signed request made from an application key, an application secret and a consumer key.
    SignedRequest,
}

/// A call that opens a support ticket through the provider's API. Only described here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TicketApi {
    /// `POST`.
    pub method: &'static str,
    /// The whole address of the call.
    pub url: &'static str,
    /// The permission the token needs, in the provider's words.
    pub scope: &'static str,
    pub auth: TicketAuth,
    /// The longest subject, in characters. Where the provider states no limit, this is our own
    /// cap, short enough for any form.
    pub summary_max: u32,
    /// The longest text, in characters (our own cap where the provider states none).
    pub description_max: u32,
    /// The right reaches far into the account, so the app asks for a key that is made only for this.
    pub own_key: bool,
}

/// One provider.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unblock {
    /// Our short name; for the five the app orders from it is `ProviderId::as_str`.
    pub id: &'static str,
    pub name: &'static str,
    /// SSH into a new server.
    pub in_ssh: Sourced<Reach>,
    /// Web into a new server (80 and 443).
    pub in_web: Sourced<Reach>,
    /// Mail into a new server (25).
    pub in_smtp: Sourced<Reach>,
    /// HTTPS out of a new server.
    pub out_https: Sourced<Reach>,
    /// Mail out of a new server (25).
    pub out_smtp: Sourced<Reach>,
    /// Mail submission out (587).
    pub out_587: Sourced<Reach>,
    /// Mail submission out (465).
    pub out_465: Sourced<Reach>,
    /// How port 25 is opened.
    pub way: Sourced<UnblockWay>,
    /// The page the button opens (https): the form, the panel, or the page of the rule.
    pub support_url: Sourced<&'static str>,
    pub wait: Sourced<Wait>,
    /// What they ask for.
    pub asks: Sourced<&'static [Ask]>,
    /// The ticket call of the API, or `None` where the API has none (the cite says what was
    /// looked at).
    pub ticket_api: Sourced<Option<TicketApi>>,
}

impl Unblock {
    /// The reach of one path.
    #[must_use]
    pub const fn reach(&self, channel: Channel) -> Sourced<Reach> {
        match channel {
            Channel::InSsh => self.in_ssh,
            Channel::InWeb => self.in_web,
            Channel::InSmtp => self.in_smtp,
            Channel::OutHttps => self.out_https,
            Channel::OutSmtp => self.out_smtp,
            Channel::Out587 => self.out_587,
            Channel::Out465 => self.out_465,
        }
    }

    /// Whether a ticket text makes sense for this provider.
    #[must_use]
    pub const fn ticket_possible(&self) -> bool {
        self.way.value.has_ticket()
    }
}

const NO_ASKS: [Ask; 0] = [];
const ASK_HETZNER: [Ask; 3] = [Ask::AccountAge, Ask::PaidInvoice, Ask::UseCase];
const ASK_LINODE: [Ask; 5] = [Ask::ContactName, Ask::UseCase, Ask::DomainNames, Ask::SpfDkimDmarc, Ask::ReverseDns];
const ASK_VULTR: [Ask; 3] = [Ask::UseCase, Ask::SpfDkimDmarc, Ask::Volume];
const ASK_ID: [Ask; 1] = [Ask::IdentityProof];
const ASK_UPCLOUD: [Ask; 3] = [Ask::IdentityProof, Ask::PaymentProof, Ask::UseCase];
const ASK_IONOS: [Ask; 3] = [Ask::DomainNames, Ask::ReverseDns, Ask::Spf];

const FAQ_HETZNER: &str = "https://docs.hetzner.com/cloud/servers/faq/";
const FIREWALL_HETZNER: &str = "https://docs.hetzner.com/cloud/firewalls/overview/";
const LIMITS_HETZNER: &str = "https://console.hetzner.com/limits";
const SEND_EMAIL_LINODE: &str = "https://techdocs.akamai.com/cloud-computing/docs/send-email";
const SMTP_VULTR: &str = "https://docs.vultr.com/support/products/compute/why-is-smtp-blocked";
const SMTP_DO: &str = "https://docs.digitalocean.com/support/why-is-smtp-blocked/";
const FAQ_BUYVM: &str = "https://wiki.buyvm.net/doku.php/faq";
const BASELINE_SCALEWAY: &str = "https://raw.githubusercontent.com/scaleway/docs-content/main/pages/use-cases/security/security-baseline.mdx";
const SECURITY_GROUP_OVH: &str = "https://raw.githubusercontent.com/ovh/ovhcloud-docs/develop/docs/en/guides/public-cloud/compute/setup-security-group.mdx";
const MAIL_OVH: &str = "https://raw.githubusercontent.com/ovh/ovhcloud-docs/develop/docs/en/guides/bare-metal-cloud/dedicated-servers/mail-sending-optimization.mdx";
const SUPPORT_OVH: &str = "https://raw.githubusercontent.com/ovh/ovhcloud-docs/develop/docs/en/guides/account-and-service-management/account-information/faq-support.mdx";
const SMTP_SCALEWAY: &str = "https://raw.githubusercontent.com/scaleway/docs-content/main/pages/instances/how-to/send-emails-from-your-instance.mdx";

/// The providers read on 2026-12-09.
pub static TABLE: [Unblock; 15] = [
    // Read on 2026-12-28: closed ports are not mentioned on the pages.
    Unblock {
        id: "worldstream",
        name: "Worldstream",
        in_ssh: src(Reach::Unknown, NOT_FOUND),
        in_web: src(Reach::Unknown, NOT_FOUND),
        in_smtp: src(Reach::Unknown, NOT_FOUND),
        out_https: src(Reach::Unknown, NOT_FOUND),
        out_smtp: src(Reach::Unknown, NOT_FOUND),
        out_587: src(Reach::Unknown, NOT_FOUND),
        out_465: src(Reach::Unknown, NOT_FOUND),
        way: src(UnblockWay::Unknown, NOT_FOUND),
        support_url: src("https://www.worldstream.com/en/contact/", NOT_FOUND),
        wait: src(Wait::Unstated, NOT_FOUND),
        asks: src(&NO_ASKS, NOT_FOUND),
        ticket_api: src(None, NOT_FOUND),
    },
    Unblock {
        id: "hetzner",
        name: "Hetzner",
        in_ssh: src(Reach::Open, search(FIREWALL_HETZNER)),
        in_web: src(Reach::Open, search(FIREWALL_HETZNER)),
        in_smtp: src(Reach::Open, silent(FAQ_HETZNER)),
        out_https: src(Reach::Open, silent(FAQ_HETZNER)),
        out_smtp: src(Reach::ClosedAtFirst, page(FAQ_HETZNER)),
        out_587: src(Reach::Open, page(FAQ_HETZNER)),
        out_465: src(Reach::ClosedAtFirst, page(FAQ_HETZNER)),
        way: src(UnblockWay::WaitThenRequest, page(FAQ_HETZNER)),
        support_url: src(LIMITS_HETZNER, page(FAQ_HETZNER)),
        wait: src(Wait::MonthThenRequest, page(FAQ_HETZNER)),
        asks: src(&ASK_HETZNER, page(FAQ_HETZNER)),
        ticket_api: src(None, page("https://docs.hetzner.cloud/cloud.spec.json")),
    },
    Unblock {
        id: "linode",
        name: "Linode",
        in_ssh: src(Reach::Open, page("https://techdocs.akamai.com/cloud-computing/docs/create-a-compute-instance")),
        in_web: src(Reach::Open, page("https://www.akamai.com/blog/cloud/linode-interfaces-default-firewall-generally-available")),
        in_smtp: src(Reach::Open, silent(SEND_EMAIL_LINODE)),
        out_https: src(Reach::Open, silent(SEND_EMAIL_LINODE)),
        out_smtp: src(Reach::ClosedAtFirst, page(SEND_EMAIL_LINODE)),
        out_587: src(Reach::ClosedAtFirst, page(SEND_EMAIL_LINODE)),
        out_465: src(Reach::ClosedAtFirst, page(SEND_EMAIL_LINODE)),
        way: src(UnblockWay::Ticket, page(SEND_EMAIL_LINODE)),
        support_url: src("https://cloud.linode.com/support/tickets", page("https://techdocs.akamai.com/cloud-computing/docs/help-and-support")),
        wait: src(Wait::Unstated, NOT_FOUND),
        asks: src(&ASK_LINODE, page(SEND_EMAIL_LINODE)),
        ticket_api: src(
            Some(TicketApi { method: "POST", url: "https://api.linode.com/v4/support/tickets", scope: "account:read_write", auth: TicketAuth::Bearer, summary_max: 64, description_max: 65_000, own_key: true }),
            page("https://techdocs.akamai.com/linode-api/reference/post-ticket.md"),
        ),
    },
    Unblock {
        id: "vultr",
        name: "Vultr",
        in_ssh: src(Reach::Unknown, NOT_FOUND),
        in_web: src(Reach::Unknown, NOT_FOUND),
        in_smtp: src(Reach::Open, silent(SMTP_VULTR)),
        out_https: src(Reach::Open, silent(SMTP_VULTR)),
        out_smtp: src(Reach::ClosedAtFirst, page(SMTP_VULTR)),
        out_587: src(Reach::RelayOnly, page(SMTP_VULTR)),
        out_465: src(Reach::RelayOnly, page(SMTP_VULTR)),
        way: src(UnblockWay::Ticket, page(SMTP_VULTR)),
        support_url: src("https://my.vultr.com/support/create_ticket/", search("https://docs.vultr.com/platform/other/tickets/create")),
        wait: src(Wait::Unstated, NOT_FOUND),
        asks: src(&ASK_VULTR, page(SMTP_VULTR)),
        ticket_api: src(
            Some(TicketApi { method: "POST", url: "https://api.vultr.com/v2/tickets", scope: "API key of the account", auth: TicketAuth::Bearer, summary_max: 120, description_max: 10_000, own_key: false }),
            page("https://docs.vultr.com/platform/other/tickets/create"),
        ),
    },
    Unblock {
        id: "digitalocean",
        name: "DigitalOcean",
        in_ssh: src(Reach::Unknown, NOT_FOUND),
        in_web: src(Reach::Unknown, NOT_FOUND),
        in_smtp: src(Reach::Open, silent("https://docs.digitalocean.com/products/droplets/details/limits/")),
        out_https: src(Reach::Open, silent("https://docs.digitalocean.com/products/droplets/details/limits/")),
        out_smtp: src(Reach::Blocked, page(SMTP_DO)),
        out_587: src(Reach::Blocked, page(SMTP_DO)),
        out_465: src(Reach::Blocked, page(SMTP_DO)),
        way: src(UnblockWay::NotAtAll, page(SMTP_DO)),
        support_url: src(SMTP_DO, page(SMTP_DO)),
        wait: src(Wait::Unstated, NOT_FOUND),
        asks: src(&NO_ASKS, NOT_FOUND),
        ticket_api: src(None, page("https://github.com/digitalocean/openapi")),
    },
    Unblock {
        id: "buyvm",
        name: "BuyVM",
        in_ssh: src(Reach::Open, page(FAQ_BUYVM)),
        in_web: src(Reach::Open, page(FAQ_BUYVM)),
        in_smtp: src(Reach::Unknown, NOT_FOUND),
        out_https: src(Reach::Open, page(FAQ_BUYVM)),
        out_smtp: src(Reach::ClosedAtFirst, page(FAQ_BUYVM)),
        out_587: src(Reach::ClosedAtFirst, search("https://learnwithhasan.com/vps-providers/buyvm/")),
        out_465: src(Reach::ClosedAtFirst, search("https://learnwithhasan.com/vps-providers/buyvm/")),
        way: src(UnblockWay::Ticket, page(FAQ_BUYVM)),
        support_url: src("https://my.frantech.ca/submitticket.php", page(FAQ_BUYVM)),
        wait: src(Wait::Unstated, NOT_FOUND),
        asks: src(&NO_ASKS, NOT_FOUND),
        ticket_api: src(None, page("https://wiki.buyvm.net/doku.php/clientapi")),
    },
    Unblock {
        id: "scaleway",
        name: "Scaleway",
        in_ssh: src(Reach::Open, page(BASELINE_SCALEWAY)),
        in_web: src(Reach::Open, page(BASELINE_SCALEWAY)),
        in_smtp: src(Reach::Open, page(BASELINE_SCALEWAY)),
        out_https: src(Reach::Open, page(BASELINE_SCALEWAY)),
        out_smtp: src(Reach::ClosedAtFirst, page(SMTP_SCALEWAY)),
        out_587: src(Reach::ClosedAtFirst, page(SMTP_SCALEWAY)),
        out_465: src(Reach::ClosedAtFirst, page(SMTP_SCALEWAY)),
        way: src(UnblockWay::CheckboxAfterIdentity, page(SMTP_SCALEWAY)),
        support_url: src("https://www.scaleway.com/en/docs/instances/how-to/send-emails-from-your-instance/", memory(SMTP_SCALEWAY)),
        wait: src(Wait::Instant, page(SMTP_SCALEWAY)),
        asks: src(&ASK_ID, page(SMTP_SCALEWAY)),
        ticket_api: src(None, page("https://github.com/scaleway/scaleway-sdk-go/tree/master/api")),
    },
    Unblock {
        id: "ovhcloud",
        name: "OVHcloud",
        in_ssh: src(Reach::Open, page(SECURITY_GROUP_OVH)),
        in_web: src(Reach::Open, page(SECURITY_GROUP_OVH)),
        in_smtp: src(Reach::Open, silent(MAIL_OVH)),
        out_https: src(Reach::Open, silent(SECURITY_GROUP_OVH)),
        out_smtp: src(Reach::Disputed, page("https://docs.us.ovhcloud.com/en/bare-metal-cloud/vps/faq")),
        out_587: src(Reach::Disputed, page(MAIL_OVH)),
        out_465: src(Reach::Unknown, silent(MAIL_OVH)),
        way: src(UnblockWay::Ticket, page("https://docs.us.ovhcloud.com/en/bare-metal-cloud/vps/faq")),
        support_url: src("https://help.ovhcloud.com/csm?id=csm_get_help", page(SUPPORT_OVH)),
        wait: src(Wait::Unstated, silent(MAIL_OVH)),
        asks: src(&NO_ASKS, silent(MAIL_OVH)),
        ticket_api: src(
            Some(TicketApi {
                method: "POST",
                url: "https://eu.api.ovh.com/v1/support/tickets/create",
                scope: "account:apiovh:support/tickets/create",
                auth: TicketAuth::SignedRequest,
                summary_max: 120,
                description_max: 10_000,
                own_key: true,
            }),
            page("https://eu.api.ovh.com/v1/support.json"),
        ),
    },
    Unblock {
        id: "netcup",
        name: "netcup",
        in_ssh: src(Reach::Open, page("https://www.netcup.com/en/helpcenter/documentation/server/firewall")),
        in_web: src(Reach::Open, page("https://www.netcup.com/en/helpcenter/documentation/server/firewall")),
        in_smtp: src(Reach::Disputed, page("https://www.netcup.com/en/helpcenter/documentation/server/firewall")),
        out_https: src(Reach::Open, page("https://www.netcup.com/en/helpcenter/documentation/server/firewall")),
        out_smtp: src(Reach::ClosedAtFirst, page("https://www.netcup.com/en/helpcenter/documentation/server/firewall")),
        out_587: src(Reach::ClosedAtFirst, PANEL_NETCUP),
        out_465: src(Reach::ClosedAtFirst, PANEL_NETCUP),
        way: src(UnblockWay::PanelRule { rule: "netcup Mail block", button: "Delete" }, PANEL_NETCUP),
        support_url: src("https://www.servercontrolpanel.de/", page("https://www.netcup.com/en/helpcenter/documentation/server/firewall")),
        wait: src(Wait::Instant, search("https://forum.netcup.de/thread/22247-netcup-firewall-blockiert-smtp-ports-warum/")),
        asks: src(&NO_ASKS, NOT_FOUND),
        ticket_api: src(None, page("https://www.servercontrolpanel.de/scp-core/api/v1/openapi")),
    },
    Unblock {
        id: "ionos",
        name: "IONOS",
        in_ssh: src(Reach::Open, page("https://www.ionos.com/help/server-cloud-infrastructure/migrated-cloud-servers/getting-started-migrated-cloud-servers-and-vps/vps-getting-started/")),
        in_web: src(Reach::Open, page("https://www.ionos.com/help/server-cloud-infrastructure/migrated-cloud-servers/getting-started-migrated-cloud-servers-and-vps/vps-getting-started/")),
        in_smtp: src(Reach::ClosedAtFirst, page("https://www.ionos.com/help/server-cloud-infrastructure/firewall-policies/notes-on-the-external-firewall/")),
        out_https: src(Reach::Open, page("https://docs.ionos.com/cloud/network-services/vdc-networking/networks-faq")),
        out_smtp: src(Reach::ClosedAtFirst, page("https://www.ionos.com/help/server-cloud-infrastructure/firewall-policies/unblocking-port-25-for-sending-emails/")),
        out_587: src(Reach::Unknown, silent("https://www.ionos.com/help/server-cloud-infrastructure/getting-started/cloud-servers-getting-started/")),
        out_465: src(Reach::Unknown, silent("https://www.ionos.com/help/server-cloud-infrastructure/getting-started/cloud-servers-getting-started/")),
        way: src(UnblockWay::Phone, page("https://www.ionos.com/help/server-cloud-infrastructure/firewall-policies/unblocking-port-25-for-sending-emails/")),
        support_url: src("https://www.ionos.com/help/server-cloud-infrastructure/firewall-policies/unblocking-port-25-for-sending-emails/", page("https://www.ionos.com/help/server-cloud-infrastructure/firewall-policies/unblocking-port-25-for-sending-emails/")),
        wait: src(Wait::Instant, page("https://www.ionos.com/help/server-cloud-infrastructure/firewall-policies/unblocking-port-25-for-sending-emails/")),
        asks: src(&ASK_IONOS, page("https://www.ionos.com/help/server-cloud-infrastructure/firewall-policies/unblocking-port-25-for-sending-emails/")),
        ticket_api: src(None, page("https://github.com/ionos-cloud/sdk-go/tree/master/docs/api")),
    },
    Unblock {
        id: "contabo",
        name: "Contabo",
        in_ssh: src(Reach::Open, page("https://help.contabo.com/en/support/solutions/articles/103000406861-managing-port-access-and-os-level-firewall-on-your-server")),
        in_web: src(Reach::Open, page("https://help.contabo.com/en/support/solutions/articles/103000406861-managing-port-access-and-os-level-firewall-on-your-server")),
        in_smtp: src(Reach::Open, page("https://help.contabo.com/en/support/solutions/articles/103000406861-managing-port-access-and-os-level-firewall-on-your-server")),
        out_https: src(Reach::Open, page("https://help.contabo.com/en/support/solutions/articles/103000370782-how-to-reduce-outgoing-traffic")),
        out_smtp: src(Reach::Open, page("https://help.contabo.com/en/support/solutions/articles/103000370782-how-to-reduce-outgoing-traffic")),
        out_587: src(Reach::Open, page("https://help.contabo.com/en/support/solutions/articles/103000370782-how-to-reduce-outgoing-traffic")),
        out_465: src(Reach::Open, page("https://help.contabo.com/en/support/solutions/articles/103000370782-how-to-reduce-outgoing-traffic")),
        way: src(UnblockWay::NotNeeded, page("https://help.contabo.com/en/support/solutions/articles/103000370782-how-to-reduce-outgoing-traffic")),
        support_url: src("https://my.contabo.com/support/contact-us", page("https://help.contabo.com/en/support/solutions/articles/103000371991-how-do-i-submit-a-ticket-to-contabo-customer-support-")),
        wait: src(Wait::Unstated, silent("https://help.contabo.com/en/support/solutions/articles/103000371991-how-do-i-submit-a-ticket-to-contabo-customer-support-")),
        asks: src(&NO_ASKS, silent("https://help.contabo.com/en/support/solutions/articles/103000371991-how-do-i-submit-a-ticket-to-contabo-customer-support-")),
        ticket_api: src(None, page("https://api.contabo.com/api-v1.yaml")),
    },
    Unblock {
        id: "upcloud",
        name: "UpCloud",
        in_ssh: src(Reach::Open, page("https://upcloud.com/docs/guides/managing-firewall/")),
        in_web: src(Reach::Open, page("https://upcloud.com/docs/guides/managing-firewall/")),
        in_smtp: src(Reach::Unknown, silent("https://upcloud.com/docs/products/networking/firewall/")),
        out_https: src(Reach::Open, page("https://upcloud.com/docs/products/networking/faq/")),
        out_smtp: src(Reach::ClosedAtFirst, page("https://upcloud.com/docs/guides/sending-email-smtp-best-practices/")),
        out_587: src(Reach::Open, page("https://upcloud.com/docs/guides/sending-email-smtp-best-practices/")),
        out_465: src(Reach::Open, page("https://upcloud.com/docs/guides/sending-email-smtp-best-practices/")),
        way: src(UnblockWay::Ticket, page("https://upcloud.com/docs/guides/sending-email-smtp-best-practices/")),
        support_url: src("https://upcloud.com/contact/", page("https://upcloud.com/docs/guides/sending-email-smtp-best-practices/")),
        wait: src(Wait::UpToHours(72), search("https://upcloud.com/docs/guides/sending-email-smtp-best-practices/")),
        asks: src(&ASK_UPCLOUD, page("https://upcloud.com/docs/products/networking/firewall/")),
        ticket_api: src(None, silent("https://developers.upcloud.com/")),
    },
    Unblock {
        id: "exoscale",
        name: "Exoscale",
        in_ssh: src(Reach::ClosedAtFirst, page("https://community.exoscale.com/product/networking/security-group/overview/")),
        in_web: src(Reach::ClosedAtFirst, page("https://community.exoscale.com/product/networking/security-group/overview/")),
        in_smtp: src(Reach::ClosedAtFirst, page("https://community.exoscale.com/product/networking/security-group/overview/")),
        out_https: src(Reach::Open, page("https://community.exoscale.com/product/networking/security-group/how-to/restrict-outbound-traffic/index.md")),
        out_smtp: src(Reach::ClosedAtFirst, page("https://community.exoscale.com/product/networking/security-group/overview/")),
        out_587: src(Reach::Unknown, silent("https://community.exoscale.com/product/networking/security-group/overview/")),
        out_465: src(Reach::Unknown, silent("https://community.exoscale.com/product/networking/security-group/overview/")),
        way: src(UnblockWay::Ticket, page("https://community.exoscale.com/product/networking/security-group/overview/")),
        support_url: src("https://community.exoscale.com/product/networking/security-group/overview/", page("https://community.exoscale.com/product/networking/security-group/overview/")),
        wait: src(Wait::Unstated, silent("https://www.exoscale.com/support/")),
        asks: src(&NO_ASKS, silent("https://community.exoscale.com/product/networking/security-group/overview/")),
        ticket_api: src(None, silent("https://openapi-v2.exoscale.com/")),
    },
    Unblock {
        id: "hostinger",
        name: "Hostinger",
        in_ssh: src(Reach::Unknown, silent("https://www.hostinger.com/support/8172641-how-to-use-a-managed-vps-firewall-at-hostinger/")),
        in_web: src(Reach::Unknown, silent("https://www.hostinger.com/support/8172641-how-to-use-a-managed-vps-firewall-at-hostinger/")),
        in_smtp: src(Reach::Unknown, silent("https://www.hostinger.com/support/7854530-is-smtp-port-25-blocked-on-hostinger-vps/")),
        out_https: src(Reach::Unknown, silent("https://developers.hostinger.com/openapi/openapi.json")),
        out_smtp: src(Reach::Capped, page("https://www.hostinger.com/support/7854530-is-smtp-port-25-blocked-on-hostinger-vps/")),
        out_587: src(Reach::Unknown, silent("https://www.hostinger.com/support/how-to-fix-smtp-email-sending-errors-on-hostinger/")),
        out_465: src(Reach::Unknown, silent("https://www.hostinger.com/support/how-to-fix-smtp-email-sending-errors-on-hostinger/")),
        way: src(UnblockWay::NotAtAll, page("https://www.hostinger.com/support/7854530-is-smtp-port-25-blocked-on-hostinger-vps/")),
        support_url: src("https://www.hostinger.com/support/7854530-is-smtp-port-25-blocked-on-hostinger-vps/", page("https://www.hostinger.com/support/7854530-is-smtp-port-25-blocked-on-hostinger-vps/")),
        wait: src(Wait::Unstated, silent("https://www.hostinger.com/support/7854530-is-smtp-port-25-blocked-on-hostinger-vps/")),
        asks: src(&NO_ASKS, silent("https://www.hostinger.com/support/7854530-is-smtp-port-25-blocked-on-hostinger-vps/")),
        ticket_api: src(None, page("https://developers.hostinger.com/openapi/openapi.json")),
    },
    Unblock {
        id: "mythicbeasts",
        name: "Mythic Beasts",
        in_ssh: src(Reach::Unknown, silent("https://www.mythic-beasts.com/support/api/vps/quickstart")),
        in_web: src(Reach::Unknown, silent("https://www.mythic-beasts.com/support/servers/virtual/getting_started")),
        in_smtp: src(Reach::Unknown, silent("https://www.mythic-beasts.com/support/servers/virtual/getting_started")),
        out_https: src(Reach::Unknown, silent("https://www.mythic-beasts.com/support/servers/virtual")),
        out_smtp: src(Reach::Unknown, silent("https://www.mythic-beasts.com/support/servers/virtual")),
        out_587: src(Reach::Unknown, silent("https://www.mythic-beasts.com/support/servers/virtual")),
        out_465: src(Reach::Unknown, silent("https://www.mythic-beasts.com/support/servers/virtual")),
        way: src(UnblockWay::Unknown, NOT_FOUND),
        support_url: src("https://www.mythic-beasts.com/support/support_email", page("https://www.mythic-beasts.com/support/support_email")),
        wait: src(Wait::Unstated, silent("https://www.mythic-beasts.com/support/support_email")),
        asks: src(&NO_ASKS, silent("https://www.mythic-beasts.com/support/support_email")),
        ticket_api: src(None, page("https://www.mythic-beasts.com/support/api")),
    },
];

/// The row of a provider by its short name (`hetzner`, `linode`, ...).
#[must_use]
pub fn of(id: &str) -> Option<&'static Unblock> {
    TABLE.iter().find(|row| row.id == id)
}

/// What the app shows about port 25 of a provider.
/// Words and flags only. A flag that is `false` is shown as "not confirmed".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    /// How it is opened, with the provider as `provider`.
    pub way: Words,
    /// How long it takes.
    pub wait: Words,
    /// What they ask for.
    pub asks: Vec<Words>,
    /// The page to open (https), or empty when none is known.
    pub url: &'static str,
    /// A written request makes sense (the app can write the text).
    pub ticket_text: bool,
    /// The API of the provider has a ticket call (the app may offer to send, after a preview and
    /// an explicit press).
    pub ticket_call: bool,
    pub way_verified: bool,
    pub wait_verified: bool,
    pub asks_verified: bool,
    pub url_verified: bool,
}

impl Unblock {
    /// The facts about port 25 as words, for "Add server" and the Email section.
    #[must_use]
    pub fn card(&self) -> Card {
        Card {
            way: self.way.value.words(self.name),
            wait: self.wait.value.words(),
            asks: self.asks.value.iter().map(|a| Words::new(a.key())).collect(),
            url: self.support_url.value,
            ticket_text: self.ticket_possible(),
            ticket_call: self.ticket_api.value.is_some(),
            way_verified: self.way.cite.verified(),
            wait_verified: self.wait.cite.verified(),
            asks_verified: self.asks.cite.verified(),
            url_verified: self.support_url.cite.verified(),
        }
    }
}

/// The most characters of the purpose in a ticket.
pub const PURPOSE_MAX: usize = 200;
/// The most characters of the name in a ticket.
pub const NAME_MAX: usize = 80;
/// The largest volume a ticket states: a bigger number is not the low volume the text promises.
pub const VOLUME_MAX: u32 = 100_000;

/// What the app knows and puts into the ticket.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TicketFields<'a> {
    /// The domain the mail is sent from.
    pub domain: &'a str,
    /// The address of the server.
    pub server_address: &'a str,
    /// What the server is for, in a few words.
    pub purpose: &'a str,
    /// The first and the last name of the customer, for the providers that ask for it.
    pub contact_name: Option<&'a str>,
    /// How many messages a day are expected.
    pub volume_per_day: Option<u32>,
    /// SPF, DKIM, DMARC and the reverse name are in place. When not, the text says they are being
    /// set up and will be there before any mail is sent.
    pub auth_ready: bool,
}

/// A ticket that is ready to be shown, edited and sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ticket {
    pub subject: String,
    pub body: String,
    /// What was cut to fit.
    pub notes: Vec<Words>,
}

/// One line of text from the user: no control characters, runs of white space as one space.
fn one_line(text: &str) -> String {
    text.split_whitespace().map(|word| word.chars().filter(|c| !c.is_control()).collect::<String>()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

/// The English ticket for `entry`: what the provider asks for, in the words they use, from the
/// fields the app knows. The text is English on purpose: it is read by the provider's support. It
/// makes no call and holds no secret.
///
/// # Errors
///
/// `azworkspace-vm-ticket-none` for a provider whose way has no written request,
/// `azworkspace-vm-ticket-domain-bad`, `azworkspace-vm-ticket-purpose-empty`,
/// `azworkspace-vm-ticket-need-name`, and the words of `parse_server_address` for an address that
/// cannot be a server on the internet.
pub fn ticket(entry: &Unblock, fields: &TicketFields<'_>) -> Outcome<Ticket> {
    if !entry.ticket_possible() {
        return Err(Words::new("azworkspace-vm-ticket-none").arg("provider", entry.name));
    }
    let limits = Limits::default();
    let domain = reverse_name(fields.domain).map_err(|_| Words::new("azworkspace-vm-ticket-domain-bad"))?;
    let address = parse_server_address(fields.server_address, &limits)?;
    let mut notes = Vec::new();

    let purpose = one_line(fields.purpose);
    if purpose.is_empty() {
        return Err(Words::new("azworkspace-vm-ticket-purpose-empty"));
    }
    let (purpose, cut) = cap_text(&purpose, PURPOSE_MAX, "azworkspace-vm-ticket-purpose-cut");
    notes.extend(cut);

    let asks_name = entry.asks.value.contains(&Ask::ContactName);
    let name = fields.contact_name.map(one_line).filter(|n| !n.is_empty());
    let name = match (asks_name, name) {
        (true, None) => return Err(Words::new("azworkspace-vm-ticket-need-name").arg("provider", entry.name)),
        (_, Some(name)) => {
            let (name, cut) = cap_text(&name, NAME_MAX, "azworkspace-vm-ticket-name-cut");
            notes.extend(cut);
            Some(name)
        }
        (false, None) => None,
    };

    let volume = fields.volume_per_day.filter(|v| *v > 0).map(|v| {
        if v > VOLUME_MAX {
            notes.push(Words::new("azworkspace-vm-ticket-volume-cut").arg("max", VOLUME_MAX));
        }
        v.min(VOLUME_MAX)
    });

    let mut body = String::new();
    body.push_str("Hello,\n\n");
    body.push_str(&format!("please allow outgoing connections on TCP port 25 from my server {address}.\n\n"));
    body.push_str(&format!("Domain: {domain}\nServer address: {address}\nWhat the server is for: {purpose}\n"));
    if let Some(name) = &name {
        body.push_str(&format!("Name: {name}\n"));
    }
    body.push('\n');
    body.push_str("This is the mail server of one small business. The volume is low. ");
    if let Some(volume) = volume {
        body.push_str(&format!("I expect about {volume} messages a day. "));
    }
    body.push_str("There is no bulk mail, no newsletter and no purchased address list.\n\n");
    if fields.auth_ready {
        body.push_str(&format!("SPF, DKIM and DMARC are set up for {domain}. The reverse DNS record of {address} names the host name of the mail server.\n"));
    } else {
        body.push_str(&format!("SPF, DKIM and DMARC for {domain} and the reverse DNS record of {address} are being set up now. They will be in place before I send any mail.\n"));
    }
    body.push_str("Only signed-in users can send mail through the server, so it is not an open relay.\n\n");
    body.push_str("Thank you for your help.\n");

    // the subject fits the shortest limit of the providers' own forms (Linode: 64 characters)
    let subject_max = entry.ticket_api.value.map_or(120, |api| api.summary_max as usize);
    let subject = cap_text(&format!("Port 25 request: small business mail server for {domain}"), subject_max, "azworkspace-vm-ticket-purpose-cut").0;
    Ok(Ticket { subject, body, notes })
}

#[cfg(test)]
#[path = "unblock_test.rs"]
mod unblock_test;
