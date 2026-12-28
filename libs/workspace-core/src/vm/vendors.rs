//! The vendors "Add server" leads to: what a small server costs there, where it can stand, the
//! page on which a person makes one, and the steps on that page. A person orders on the page of the
//! vendor, with an account and a payment of their own. The app opens the page and nothing more: it
//! sends no order, asks for no access to the account and gets nothing for it.
//!
//! The rows are data and hold no secret. Every number was read on the public pages in
//! [`Vendor::sources`] on the day [`READ_ON`], and the page of the app shows that day. A person who
//! reads the pages again moves the day. What the network of a vendor allows is in
//! [`super::unblock`], under the same id, with a day of its own.
//!
//! The plan of a row is the smallest one with [`LEAST_MEMORY_GB`] of memory: less than that runs no
//! mail server. Only an address of this table is ever opened ([`Vendor::page`]).

use super::unblock::{self, Unblock};

/// The day the rows were read.
pub const READ_ON: &str = "2026-12-24";
/// The least memory of a plan of the table, in GB.
pub const LEAST_MEMORY_GB: u32 = 2;
/// What a dollar is worth in euros, roughly, in hundredths. It sorts the list and is shown nowhere.
const DOLLAR_IN_EURO_CENTS: u64 = 90;

/// The money a vendor asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Currency {
    Eur,
    Usd,
}

impl Currency {
    /// The code on the screen.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Currency::Eur => "EUR",
            Currency::Usd => "USD",
        }
    }
}

/// What the price says about the tax.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tax {
    /// The tax of the buyer's country is added.
    Added,
    /// So many per cent are in the price.
    Included { percent: u64 },
    /// The pages of the vendor do not say it.
    NotSaid,
}

/// How long a person is bound at that price.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Term {
    /// A month or less.
    Month,
    /// So many months.
    Months(u32),
}

/// The plan of a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plan {
    /// Its name on the page of the vendor.
    pub name: &'static str,
    pub cpus: u32,
    pub memory_gb: u32,
    pub disk_gb: u32,
    /// The price of a month, in hundredths of the currency.
    pub cents: u64,
    pub currency: Currency,
    pub tax: Tax,
    pub term: Term,
}

impl Plan {
    /// The price without tax in hundredths of a euro, roughly: what [`super::list::Sort::Price`] compares.
    #[must_use]
    pub const fn net_euro_cents(&self) -> u64 {
        let net = match self.tax {
            Tax::Added | Tax::NotSaid => self.cents,
            Tax::Included { percent } => self.cents * 100 / (100 + percent),
        };
        match self.currency {
            Currency::Eur => net,
            Currency::Usd => net * DOLLAR_IN_EURO_CENTS / 100,
        }
    }
}

/// The system of the server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum System {
    /// The person chooses this one.
    Choose(&'static str),
    /// The server comes with this one.
    Comes(&'static str),
}

/// How a person comes into the new server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FirstWay {
    /// The order takes the public key: the app can sign in as `user` at once.
    Key { user: &'static str },
    /// The vendor sends a password of `user`: the app signs in with it once and puts the key in.
    Password { user: &'static str },
    /// A Windows server. The person pastes one line into PowerShell there, and the machine asks to join.
    Windows,
    /// The pages do not say which of them.
    NotSaid,
}

/// The user of a server whose company names no other one.
pub const ROOT: &str = "root";

impl FirstWay {
    /// The user that the app signs in as when the person typed none. An ordinary one gets its rights from `sudo`.
    #[must_use]
    pub const fn user(self) -> &'static str {
        match self {
            FirstWay::Key { user } | FirstWay::Password { user } => user,
            FirstWay::Windows | FirstWay::NotSaid => ROOT,
        }
    }
}

/// The language a page of a vendor opens in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageLanguage {
    English,
    German,
}

/// A page or a button of a vendor, in the languages the app has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Both {
    en: &'static str,
    de: &'static str,
}

impl Both {
    /// The vendor has one for every language.
    const fn same(text: &'static str) -> Both {
        Both { en: text, de: text }
    }

    const fn of(self, language: PageLanguage) -> &'static str {
        match language {
            PageLanguage::English => self.en,
            PageLanguage::German => self.de,
        }
    }
}

/// One vendor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Vendor {
    pub id: &'static str,
    /// The id of its row in [`super::unblock::TABLE`].
    network: &'static str,
    pub name: &'static str,
    page: Both,
    pub plan: Plan,
    /// The same size with another processor, when there is one.
    pub arm: Option<Plan>,
    /// The countries this plan can stand in (two capital letters), in the order of the alphabet.
    pub countries: &'static [&'static str],
    pub system: System,
    pub first: FirstWay,
    /// What a person does on the page, in order: keys of the words. Each may use `$plan`, `$system` and `$button`.
    pub steps: &'static [&'static str],
    /// The name of the button that orders, as the page of the vendor has it.
    button: Both,
    /// The public pages the row was read on.
    pub sources: &'static [&'static str],
}

impl Vendor {
    /// The page on which a server is made.
    #[must_use]
    pub const fn page(&self, language: PageLanguage) -> &'static str {
        self.page.of(language)
    }

    /// The button on that page that orders.
    #[must_use]
    pub const fn button(&self, language: PageLanguage) -> &'static str {
        self.button.of(language)
    }

    /// What is known of its network.
    #[must_use]
    pub fn network(&self) -> Option<&'static Unblock> {
        unblock::of(self.network)
    }
}

const UBUNTU: System = System::Choose("Ubuntu 24.04");

/// The smallest server of netcup, with either processor.
const NETCUP: Plan = Plan { name: "", cpus: 2, memory_gb: 4, disk_gb: 64, cents: 950, currency: Currency::Eur, tax: Tax::Included { percent: 19 }, term: Term::Month };

/// The vendors, by name. The page of the app sorts them ([`super::list::lines`]).
pub static VENDORS: [Vendor; 8] = [
    Vendor {
        id: "buyvm",
        network: "buyvm",
        name: "BuyVM",
        page: Both::same("https://my.frantech.ca/cart.php?gid=37"),
        plan: Plan { name: "RYZEN KVM 2GB", cpus: 1, memory_gb: 2, disk_gb: 40, cents: 1000, currency: Currency::Usd, tax: Tax::NotSaid, term: Term::Month },
        arm: None,
        countries: &["CH", "US"],
        system: UBUNTU,
        first: FirstWay::NotSaid,
        steps: &["azworkspace-vendor-buyvm-1", "azworkspace-vendor-buyvm-2", "azworkspace-vendor-buyvm-3"],
        button: Both::same("Order Now"),
        sources: &["https://buyvm.net/kvm-dedicated-server-slices/", "https://my.frantech.ca/cart.php?gid=37"],
    },
    Vendor {
        id: "digitalocean",
        network: "digitalocean",
        name: "DigitalOcean",
        page: Both::same("https://cloud.digitalocean.com/droplets/new"),
        plan: Plan { name: "Basic, 2 GB", cpus: 1, memory_gb: 2, disk_gb: 50, cents: 1200, currency: Currency::Usd, tax: Tax::Added, term: Term::Month },
        arm: None,
        countries: &["AU", "CA", "DE", "GB", "IN", "NL", "SG", "US"],
        system: UBUNTU,
        first: FirstWay::Key { user: ROOT },
        steps: &["azworkspace-vendor-digitalocean-1", "azworkspace-vendor-plan", "azworkspace-vendor-digitalocean-3", "azworkspace-vendor-order"],
        button: Both::same("Create Droplet"),
        sources: &["https://www.digitalocean.com/pricing/droplets", "https://docs.digitalocean.com/products/droplets/how-to/create/"],
    },
    Vendor {
        id: "hetzner",
        network: "hetzner",
        name: "Hetzner",
        page: Both::same("https://console.hetzner.com/projects"),
        plan: Plan { name: "CX23", cpus: 2, memory_gb: 4, disk_gb: 40, cents: 599, currency: Currency::Eur, tax: Tax::Added, term: Term::Month },
        arm: None,
        countries: &["DE", "FI"],
        system: UBUNTU,
        first: FirstWay::Key { user: ROOT },
        steps: &["azworkspace-vendor-hetzner-1", "azworkspace-vendor-both", "azworkspace-paste-hetzner-2", "azworkspace-vendor-order"],
        button: Both::same("CREATE & BUY NOW"),
        sources: &["https://www.hetzner.com/cloud/", "https://docs.hetzner.com/cloud/servers/getting-started/creating-a-server/"],
    },
    Vendor {
        id: "linode",
        network: "linode",
        name: "Linode (Akamai)",
        page: Both::same("https://cloud.linode.com/linodes/create"),
        plan: Plan { name: "Linode 2 GB", cpus: 1, memory_gb: 2, disk_gb: 50, cents: 1200, currency: Currency::Usd, tax: Tax::Added, term: Term::Month },
        arm: None,
        countries: &["AU", "BR", "CA", "DE", "ES", "FR", "GB", "ID", "IN", "IT", "JP", "NL", "SE", "SG", "US"],
        system: UBUNTU,
        first: FirstWay::Key { user: ROOT },
        steps: &["azworkspace-vendor-both", "azworkspace-vendor-linode-2", "azworkspace-vendor-order"],
        button: Both::same("Create Linode"),
        sources: &["https://www.linode.com/pricing/", "https://techdocs.akamai.com/cloud-computing/docs/create-a-compute-instance"],
    },
    Vendor {
        id: "netcup",
        network: "netcup",
        name: "netcup",
        page: Both { en: "https://www.netcup.com/en/server/vps", de: "https://www.netcup.com/de/server/vps" },
        // The page names both prices: 9.50 is the one of a month, and 8.26 (12 per cent less) binds for 12 months.
        plan: Plan { name: "VPS 500 G12.5", ..NETCUP },
        arm: Some(Plan { name: "VPS 500 ARM G12.5", ..NETCUP }),
        countries: &["AT", "DE", "NL", "SG", "US"],
        system: System::Comes("Debian"),
        first: FirstWay::Password { user: ROOT },
        steps: &["azworkspace-vendor-netcup-1", "azworkspace-vendor-netcup-2"],
        button: Both { en: "Order now", de: "Jetzt bestellen" },
        sources: &["https://www.netcup.com/en/server/vps", "https://www.netcup.com/de/server/vps", "https://www.netcup.com/en/server/arm-server", "https://www.netcup.com/en/blog/webhosting/new-netcup-firewall"],
    },
    Vendor {
        id: "vultr",
        network: "vultr",
        name: "Vultr",
        page: Both::same("https://my.vultr.com/deploy/"),
        plan: Plan { name: "vc2-1c-2gb", cpus: 1, memory_gb: 2, disk_gb: 55, cents: 1000, currency: Currency::Usd, tax: Tax::Added, term: Term::Month },
        arm: None,
        countries: &["AU", "BR", "CA", "CL", "DE", "ES", "FR", "GB", "IL", "IN", "IT", "JP", "KR", "MX", "NL", "PL", "SE", "SG", "US", "ZA"],
        system: UBUNTU,
        first: FirstWay::Key { user: ROOT },
        steps: &["azworkspace-vendor-vultr-1", "azworkspace-vendor-vultr-2", "azworkspace-vendor-vultr-3", "azworkspace-vendor-order"],
        button: Both::same("Deploy"),
        sources: &["https://api.vultr.com/v2/plans?type=vc2&per_page=20", "https://docs.vultr.com/products/compute/instances/provisioning"],
    },
    Vendor {
        id: "worldstream",
        network: "worldstream",
        name: "Worldstream",
        page: Both::same("https://www.worldstream.com/en/flexible-vps/standard/"),
        plan: Plan { name: "x-Small", cpus: 1, memory_gb: 2, disk_gb: 40, cents: 519, currency: Currency::Eur, tax: Tax::Added, term: Term::Month },
        arm: None,
        countries: &["DE", "NL"],
        system: UBUNTU,
        first: FirstWay::Key { user: ROOT },
        steps: &["azworkspace-vendor-both", "azworkspace-vendor-worldstream-2", "azworkspace-vendor-order"],
        button: Both::same("Order now"),
        sources: &["https://www.worldstream.com/en/flexible-vps/", "https://www.worldstream.com/en/flexible-vps/standard/"],
    },
    Vendor {
        id: "worldstream-windows",
        network: "worldstream",
        name: "Worldstream (Windows Server)",
        page: Both::same("https://www.worldstream.com/en/flexible-vps/standard/"),
        // the server at 20.77 and the licence at 25.00
        plan: Plan { name: "Medium", cpus: 4, memory_gb: 8, disk_gb: 160, cents: 4577, currency: Currency::Eur, tax: Tax::Added, term: Term::Month },
        arm: None,
        countries: &["DE", "NL"],
        system: System::Choose("Windows Server 2025 Standard"),
        first: FirstWay::Windows,
        steps: &["azworkspace-vendor-both", "azworkspace-vendor-order", "azworkspace-vendor-windows-console"],
        button: Both::same("Order now"),
        sources: &["https://www.worldstream.com/en/flexible-vps/", "https://www.worldstream.com/en/flexible-vps/standard/"],
    },
];

/// The vendor with this id.
#[must_use]
pub fn vendor(id: &str) -> Option<&'static Vendor> {
    VENDORS.iter().find(|vendor| vendor.id == id)
}

#[cfg(test)]
#[path = "vendors_test.rs"]
mod vendors_test;
