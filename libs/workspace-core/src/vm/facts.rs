//! What the user is told in plain words BEFORE ordering, per provider: whether the server can
//! send mail (port 25), who sets the reverse name, whether the IPv4 address costs extra, whether
//! the price has tax in it, and what the provider wants from a new customer.
//!
//! Every fact here was read on the provider's own pages on 2026-12-09; the pages and the dates
//! are in `briefs/vm_providers_signup_2026-12-09.md` and in the testbeds' `docs/`. A fact that
//! could not be read is not in this table: the line then says nothing about it.
//!
//! The words are localization keys ([`Words`]); nothing here is a sentence.

use super::model::{ProviderId, Tax};
use crate::words::Words;

/// What the provider does with outgoing port 25 on a new server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Port25 {
    /// Closed. It opens after a month of service and a paid first invoice, on request (Hetzner).
    MonthThenRequest,
    /// Closed for some new accounts. Support opens it after a short form (Linode).
    SupportForm,
    /// Closed. A support ticket asks for it, and the provider decides each case (Vultr, BuyVM).
    Ticket,
    /// Closed on every server, with no way to open it on the official page (DigitalOcean).
    Never,
}

/// How the reverse name of the address is set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PtrWay {
    /// The app calls the provider.
    ByApp,
    /// The app calls the provider once the address record of the mail name exists (Linode).
    ByAppAfterRecord,
    /// The app names the server after the mail name, which is how the provider takes it (DigitalOcean).
    ByRename,
    /// The user sets it in the provider's panel: no call for it, or the app has no order there (BuyVM).
    InPanel,
}

/// How hard it is to open an account and get the first server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignUp {
    Low,
    Medium,
    High,
}

/// Whether the server can run the mail server for real.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MailFit {
    /// Port 25 can be opened by a short step.
    Opens,
    /// Port 25 opens only after a wait or a decision of the provider.
    Waits,
    /// The server cannot send mail by itself.
    Cannot,
}

/// The facts of one provider.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProviderFacts {
    pub provider: ProviderId,
    pub port25: Port25,
    pub ptr: PtrWay,
    /// An IPv4 address is in the price of the server.
    pub ipv4_included: bool,
    /// Whether the listed price has the tax in it.
    pub tax: Tax,
    pub sign_up: SignUp,
}

/// The providers, in the order of [`super::model::API_PROVIDERS`] and then the guided ones.
pub static FACTS: [ProviderFacts; 5] = [
    ProviderFacts { provider: ProviderId::Hetzner, port25: Port25::MonthThenRequest, ptr: PtrWay::ByApp, ipv4_included: true, tax: Tax::Excluded, sign_up: SignUp::Medium },
    ProviderFacts { provider: ProviderId::Vultr, port25: Port25::Ticket, ptr: PtrWay::ByApp, ipv4_included: true, tax: Tax::Excluded, sign_up: SignUp::Low },
    ProviderFacts { provider: ProviderId::DigitalOcean, port25: Port25::Never, ptr: PtrWay::ByRename, ipv4_included: true, tax: Tax::Excluded, sign_up: SignUp::Medium },
    ProviderFacts { provider: ProviderId::Linode, port25: Port25::SupportForm, ptr: PtrWay::ByAppAfterRecord, ipv4_included: true, tax: Tax::Excluded, sign_up: SignUp::Low },
    ProviderFacts { provider: ProviderId::BuyVm, port25: Port25::Ticket, ptr: PtrWay::InPanel, ipv4_included: true, tax: Tax::Unknown, sign_up: SignUp::High },
];

/// The facts of `provider`.
#[must_use]
pub fn facts_of(provider: ProviderId) -> &'static ProviderFacts {
    FACTS.iter().find(|f| f.provider == provider).unwrap_or(&FACTS[0])
}

impl ProviderFacts {
    /// Whether the server can run the mail server for real, and how soon.
    #[must_use]
    pub fn mail_fit(&self) -> MailFit {
        match self.port25 {
            Port25::SupportForm => MailFit::Opens,
            Port25::MonthThenRequest | Port25::Ticket => MailFit::Waits,
            Port25::Never => MailFit::Cannot,
        }
    }

    /// What the provider does with port 25, in plain words.
    #[must_use]
    pub fn port25_words(&self) -> Words {
        let key = match self.port25 {
            Port25::MonthThenRequest => "azworkspace-vm-port25-month",
            Port25::SupportForm => "azworkspace-vm-port25-form",
            Port25::Ticket => "azworkspace-vm-port25-ticket",
            Port25::Never => "azworkspace-vm-port25-never",
        };
        Words::new(key).arg("provider", self.provider.display())
    }

    /// What to ask the provider to open port 25: for the check of the host.
    #[must_use]
    pub fn port25_ask(&self) -> Words {
        let key = match self.port25 {
            Port25::MonthThenRequest => "azworkspace-vm-port25-ask-month",
            Port25::SupportForm => "azworkspace-vm-port25-ask-form",
            Port25::Ticket => "azworkspace-vm-port25-ask-ticket",
            Port25::Never => "azworkspace-vm-port25-ask-never",
        };
        Words::new(key).arg("provider", self.provider.display())
    }

    /// Who sets the reverse name, in plain words.
    #[must_use]
    pub fn ptr_words(&self) -> Words {
        let key = match self.ptr {
            PtrWay::ByApp => "azworkspace-vm-ptr-app",
            PtrWay::ByAppAfterRecord => "azworkspace-vm-ptr-record",
            PtrWay::ByRename => "azworkspace-vm-ptr-rename",
            PtrWay::InPanel => "azworkspace-vm-ptr-panel",
        };
        Words::new(key).arg("provider", self.provider.display())
    }

    /// The one-line fix the check list shows when the reverse name is not right.
    #[must_use]
    pub fn ptr_fix(&self) -> Words {
        let key = match self.ptr {
            PtrWay::ByApp => "azworkspace-vm-ptr-fix-app",
            PtrWay::ByAppAfterRecord => "azworkspace-vm-ptr-fix-record",
            PtrWay::ByRename => "azworkspace-vm-ptr-fix-rename",
            PtrWay::InPanel => "azworkspace-vm-ptr-fix-panel",
        };
        Words::new(key).arg("provider", self.provider.display())
    }

    /// Whether the IPv4 address is in the price.
    #[must_use]
    pub fn ipv4_words(&self) -> Words {
        let key = if self.ipv4_included { "azworkspace-vm-ipv4-included" } else { "azworkspace-vm-ipv4-extra" };
        Words::new(key).arg("provider", self.provider.display())
    }

    /// Whether the price has the tax in it.
    #[must_use]
    pub fn tax_words(&self) -> Words {
        let key = match self.tax {
            Tax::Excluded => "azworkspace-vm-tax-excluded",
            Tax::Included => "azworkspace-vm-tax-included",
            Tax::Unknown => "azworkspace-vm-tax-unknown",
        };
        Words::new(key).arg("provider", self.provider.display())
    }

    /// What the provider wants from a new customer, in one line.
    #[must_use]
    pub fn account_words(&self) -> Words {
        let key = match self.provider {
            ProviderId::Hetzner => "azworkspace-vm-account-hetzner",
            ProviderId::Vultr => "azworkspace-vm-account-vultr",
            ProviderId::DigitalOcean => "azworkspace-vm-account-digitalocean",
            ProviderId::Linode => "azworkspace-vm-account-linode",
            ProviderId::BuyVm => "azworkspace-vm-account-buyvm",
        };
        Words::new(key).arg("provider", self.provider.display())
    }

    /// The lines the picker shows under a row, before the user orders anything: port 25, the
    /// reverse name, the IPv4 address, the tax.
    #[must_use]
    pub fn lines(&self) -> Vec<Words> {
        vec![self.port25_words(), self.ptr_words(), self.ipv4_words(), self.tax_words()]
    }
}

#[cfg(test)]
#[path = "facts_test.rs"]
mod facts_test;
