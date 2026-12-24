//! The vendors "Add database" leads to: what a small MySQL or MariaDB database costs there, where it
//! can stand, the page on which a person makes one, and the steps on that page. A person orders on
//! the page of the vendor, with an account and a payment of their own; the app opens the page, takes
//! the address of the database afterwards, and gets nothing for it. The same as for a server
//! ([`crate::vm::vendors`]).
//!
//! The rows are data and hold no secret. Every fact was read on the public pages in
//! [`DbVendor::sources`] on the day [`READ_ON`].
//!
//! A vendor is in the table when the database can be reached from the internet, a month has a price
//! on a public page, and its certificate is from a public authority: `azproxy` checks the
//! certificate of a database and the app has no field yet for the authority of a vendor. Read and
//! left out for that reason: DanubeData (self-signed, by its own page), OVHcloud (an authority of its
//! own), Clever Cloud and alwaysdata (their pages say nothing about it). MariaDB Cloud has no price
//! of a month on its pages.

use crate::vm::vendors::{Currency, PageLanguage, Tax};

/// The day the rows were read.
pub const READ_ON: &str = "2026-12-24";

/// What speaks at the address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    MariaDb,
    /// TiDB: another database that speaks the language of MySQL.
    TiDb,
    /// MySQL behind Vitess.
    Vitess,
}

impl Kind {
    /// Its name as its makers write it, the same in every language.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Kind::MariaDb => "MariaDB",
            Kind::TiDb => "TiDB",
            Kind::Vitess => "Vitess",
        }
    }

    /// The words key of the line that says what it is, with `$kind`.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Kind::MariaDb => "azworkspace-dbvendor-kind-itself",
            Kind::TiDb | Kind::Vitess => "azworkspace-dbvendor-kind-mysql",
        }
    }
}

/// What a month costs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Price {
    /// Nothing up to so many GB; the vendor stops the database there until the person allows it to cost money.
    FreeUpTo { gb: u32 },
    /// So many hundredths of the currency, which the page of the vendor has by its language.
    Month { cents: u64, in_english: Currency, in_german: Currency },
}

impl Price {
    /// The currency on the page in `language`.
    #[must_use]
    pub const fn currency(self, language: PageLanguage) -> Option<Currency> {
        match (self, language) {
            (Price::FreeUpTo { .. }, _) => None,
            (Price::Month { in_english, .. }, PageLanguage::English) => Some(in_english),
            (Price::Month { in_german, .. }, PageLanguage::German) => Some(in_german),
        }
    }

    /// What the list compares: hundredths without regard to the currency.
    const fn rank(self) -> u64 {
        match self {
            Price::FreeUpTo { .. } => 0,
            Price::Month { cents, .. } => cents,
        }
    }
}

/// Where the database can stand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Places {
    /// Two capital letters each, in the order of the alphabet.
    Countries(&'static [&'static str]),
    /// The pages say "Europe" and "USA" and name no country of Europe.
    EuropeOrUsa,
}

/// One vendor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DbVendor {
    pub id: &'static str,
    pub name: &'static str,
    pub kind: Kind,
    /// The name of the plan on the page of the vendor.
    pub plan: &'static str,
    pub disk_gb: u32,
    pub price: Price,
    pub tax: Tax,
    pub places: Places,
    page_en: &'static str,
    page_de: &'static str,
    /// The button that makes the database.
    button_en: &'static str,
    button_de: &'static str,
    /// What a person does on the page, in order: keys of the words. Each may use `$plan` and `$button`.
    pub steps: &'static [&'static str],
    /// The public pages the row was read on.
    pub sources: &'static [&'static str],
}

impl DbVendor {
    /// The page on which a database is made.
    #[must_use]
    pub const fn page(&self, language: PageLanguage) -> &'static str {
        match language {
            PageLanguage::English => self.page_en,
            PageLanguage::German => self.page_de,
        }
    }

    /// The button on that page.
    #[must_use]
    pub const fn button(&self, language: PageLanguage) -> &'static str {
        match language {
            PageLanguage::English => self.button_en,
            PageLanguage::German => self.button_de,
        }
    }
}

/// The vendors, by name.
pub static DB_VENDORS: [DbVendor; 3] = [
    DbVendor {
        id: "planetscale",
        name: "PlanetScale",
        kind: Kind::Vitess,
        plan: "PS-10",
        disk_gb: 10,
        // the price of the region us-east-1; the pages say that others differ
        price: Price::Month { cents: 3900, in_english: Currency::Usd, in_german: Currency::Usd },
        tax: Tax::NotSaid,
        places: Places::Countries(&["AU", "BE", "BR", "CA", "DE", "GB", "IE", "IN", "JP", "KR", "NL", "SG", "US"]),
        page_en: "https://app.planetscale.com/new",
        page_de: "https://app.planetscale.com/new",
        button_en: "Create database",
        button_de: "Create database",
        steps: &["azworkspace-dbvendor-planetscale-1", "azworkspace-dbvendor-planetscale-2", "azworkspace-dbvendor-copy"],
        sources: &[
            "https://planetscale.com/pricing",
            "https://planetscale.com/docs/planetscale-plans",
            "https://planetscale.com/docs/vitess/regions",
            "https://planetscale.com/docs/vitess/tutorials/planetscale-quick-start-guide",
            "https://planetscale.com/docs/vitess/connecting/connection-strings",
            "https://planetscale.com/docs/vitess/connecting/secure-connections",
        ],
    },
    DbVendor {
        id: "stackhero",
        name: "Stackhero",
        kind: Kind::MariaDb,
        plan: "Hobby, 2 GB RAM",
        disk_gb: 10,
        price: Price::Month { cents: 1900, in_english: Currency::Usd, in_german: Currency::Eur },
        tax: Tax::NotSaid,
        places: Places::EuropeOrUsa,
        page_en: "https://www.stackhero.io/en-US/services/MariaDB/pricing",
        page_de: "https://www.stackhero.io/de-DE/services/MariaDB/pricing",
        button_en: "Try now for free",
        button_de: "Jetzt kostenlos testen",
        steps: &["azworkspace-dbvendor-stackhero-1", "azworkspace-dbvendor-stackhero-2", "azworkspace-dbvendor-copy"],
        sources: &["https://www.stackhero.io/de-DE/services/MariaDB/pricing", "https://www.stackhero.io/en-US/services/MariaDB/documentations/Getting-started"],
    },
    DbVendor {
        id: "tidb",
        name: "TiDB Cloud",
        kind: Kind::TiDb,
        plan: "Starter",
        disk_gb: 5,
        price: Price::FreeUpTo { gb: 5 },
        tax: Tax::NotSaid,
        places: Places::Countries(&["BR", "DE", "JP", "SG", "US"]),
        page_en: "https://tidbcloud.com/tidbs",
        page_de: "https://tidbcloud.com/tidbs",
        button_en: "Create",
        button_de: "Create",
        steps: &["azworkspace-dbvendor-tidb-1", "azworkspace-dbvendor-tidb-2", "azworkspace-dbvendor-copy"],
        sources: &[
            "https://www.pingcap.com/tidb-cloud-starter-pricing-details/",
            "https://docs.pingcap.com/tidbcloud/select-cluster-tier/",
            "https://docs.pingcap.com/tidbcloud/create-tidb-cluster-serverless/",
            "https://docs.pingcap.com/tidbcloud/connect-via-standard-connection-serverless/",
            "https://docs.pingcap.com/tidbcloud/secure-connections-to-serverless-clusters/",
        ],
    },
];

/// The vendor with this id.
#[must_use]
pub fn vendor(id: &str) -> Option<&'static DbVendor> {
    DB_VENDORS.iter().find(|vendor| vendor.id == id)
}

/// What the list is sorted by. Equal lines go by name.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DbSort {
    #[default]
    Price,
    Name,
}

/// Every order, as the page shows them.
pub const DB_SORTS: [DbSort; 2] = [DbSort::Price, DbSort::Name];

impl DbSort {
    /// The words key of its name.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            DbSort::Price => "azworkspace-vendor-sort-price",
            DbSort::Name => "azworkspace-vendor-sort-name",
        }
    }
}

/// The list in the order `sort`.
#[must_use]
pub fn lines(sort: DbSort) -> Vec<&'static DbVendor> {
    let mut all: Vec<&'static DbVendor> = DB_VENDORS.iter().collect();
    all.sort_by_key(|vendor| {
        let rank = match sort {
            DbSort::Price => vendor.price.rank(),
            DbSort::Name => 0,
        };
        (rank, vendor.name.to_lowercase())
    });
    all
}

#[cfg(test)]
#[path = "database_vendors_test.rs"]
mod database_vendors_test;
