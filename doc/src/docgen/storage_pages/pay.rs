//! The two buy buttons under the prices on /sdk ("Buy storage", "Buy CI credits") and the marks of the payment methods
//! under them.
//!
//! A button links to a Stripe Payment Link, a checkout page that Stripe hosts: the site holds no key and no server code. The
//! links are in `doc/payment_links.toml`. A button whose link is empty leads to the page that says how to pay: the payment
//! section of the docs of the SDK, or the prices of CI.

use serde_derive::Deserialize;

use super::SDK_PRODUCT;
use crate::docgen::product_page;
use crate::docgen::example_block::esc;
use crate::l10n;

/// The file of the links, compiled into the binary.
pub static CONTENT: &str = include_str!("../../../payment_links.toml");

/// The start of every Payment Link.
pub const STRIPE_PREFIX: &str = "https://buy.stripe.com/";

/// The folder of the marks under the site root, and in `doc/storage_pages/`.
pub const MARK_DIR: &str = "pay";

/// The marks: `(file, name, width at a height of 24 px)`. The files are the brands' own artwork (`doc/storage_pages/pay/LOGOS.md`).
pub static MARKS: &[(&str, &str, u32)] = &[
    ("visa.png", "Visa", 74),
    ("mastercard.svg", "Mastercard", 34),
    ("amex.svg", "American Express", 24),
    ("paypal.svg", "PayPal", 85),
    ("apple-pay.svg", "Apple Pay", 37),
    ("google-pay.svg", "Google Pay", 35),
    ("usdc.svg", "USDC", 83),
];

/// The marks that bring their own frame (Apple Pay, Google Pay): shown at the full height of a chip, on no chip of ours,
/// `(file, width at a height of 32 px)`.
pub static FRAMED: &[(&str, u32)] = &[("apple-pay.svg", 50), ("google-pay.svg", 47)];

/// SEPA is shown as a word: the SEPA logo may not stand next to other marks (LOGOS.md).
pub const SEPA: &str = "SEPA";

const BUY_STORAGE: &str = "Buy storage";
const BUY_CI: &str = "Buy CI credits";
const BUY_CI_PRICES: &str = "Prices on the CI page";
const PAY_METHODS: &str = "Accepted payment methods";

/// The address of the prices of CI.
pub const CI_PRICES_HREF: &str = "/ci#prices";

/// Where the button `Buy storage` leads while `doc/payment_links.toml` has no link for it: the payment section of the docs.
pub const STORAGE_PAY_HREF: &str = "/sdk/docs#payment";

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Links {
    #[serde(default)]
    pub storage: String,
    #[serde(default)]
    pub ci_credits: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    links: Links,
}

/// The links of the file. A link that is set must be a Stripe Payment Link: `https://buy.stripe.com/` and a path of letters,
/// digits, `_` and `-`.
pub fn parse(text: &str) -> Result<Links, String> {
    let links = toml::from_str::<File>(text).map_err(|e| format!("payment_links.toml is not readable: {e}"))?.links;
    for (name, link) in [("storage", &links.storage), ("ci_credits", &links.ci_credits)] {
        if link.is_empty() {
            continue;
        }
        let path = link.strip_prefix(STRIPE_PREFIX).unwrap_or("");
        if path.is_empty() || !path.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
            return Err(format!("payment_links.toml: `{name}` is a Stripe Payment Link ({STRIPE_PREFIX}...) or empty, and is {link:?}"));
        }
    }
    Ok(links)
}

/// The links of `doc/payment_links.toml`.
pub fn links() -> Result<Links, String> {
    parse(&crate::live_templates::data("payment_links.toml", CONTENT))
}

fn key(what: &str) -> String {
    product_page::page_key(SDK_PRODUCT, what)
}

/// The words of this block with their keys, for `doc/l10n/en/products.ftl`.
pub fn mirror_entries() -> Vec<(String, String)> {
    [
        ("buy-storage", BUY_STORAGE),
        ("buy-ci", BUY_CI),
        ("buy-ci-prices", BUY_CI_PRICES),
        ("pay-methods", PAY_METHODS),
    ]
    .iter()
    .map(|(k, v)| (key(k), v.to_string()))
    .collect()
}

/// One buy button: a link to the Payment Link, or to `fallback` (a page of the site) when the link is empty.
fn button_html(link: &str, fallback: &str, label_key: &str, label: &str, primary: bool) -> String {
    let label = l10n::mirror(&key(label_key), label);
    let kind = if primary { "btn-primary" } else { "btn-secondary" };
    if link.is_empty() {
        format!("<a class=\"btn {kind} sdk-buy-btn\" href=\"{}\">{label}</a>", esc(fallback))
    } else {
        format!("<a class=\"btn {kind} sdk-buy-btn\" href=\"{}\" rel=\"noopener\">{label}</a>", esc(link))
    }
}

/// The block under the price box: the two buttons, the link to the prices of CI, and the row of marks.
pub fn buy_html(links: &Links) -> String {
    let mut marks = String::new();
    for &(file, name, width) in MARKS {
        let (class, width, height) = match FRAMED.iter().find(|(f, _)| *f == file) {
            Some(&(_, framed)) => (" class=\"sdk-pay-framed\"", framed, 32),
            None => ("", width, 24),
        };
        marks.push_str(&format!(
            "<li{class}><img src=\"/{MARK_DIR}/{file}\" alt=\"{name}\" width=\"{width}\" height=\"{height}\"></li>"
        ));
    }
    marks.push_str(&format!("<li class=\"sdk-pay-word\">{SEPA}</li>"));
    format!(
        "<div class=\"sdk-buy\">\n\
         <div class=\"sdk-buy-row\">{storage}</div>\n\
         <div class=\"sdk-buy-row\">{ci}<a class=\"sdk-buy-more\" href=\"{CI_PRICES_HREF}\">{more}</a></div>\n\
         <div class=\"sdk-pay\" role=\"group\" aria-label=\"{methods}\"><ul class=\"sdk-pay-marks\" data-i18n-en>{marks}</ul></div>\n\
         </div>\n",
        storage = button_html(&links.storage, STORAGE_PAY_HREF, "buy-storage", BUY_STORAGE, true),
        ci = button_html(&links.ci_credits, CI_PRICES_HREF, "buy-ci", BUY_CI, false),
        more = l10n::mirror(&key("buy-ci-prices"), BUY_CI_PRICES),
        methods = l10n::mirror(&key("pay-methods"), PAY_METHODS),
    )
}

/// Copies the marks to `<site>/pay/`.
pub fn write_assets(project_root: &std::path::Path, root_dir: &std::path::Path) -> anyhow::Result<()> {
    let from = project_root.join("doc").join("storage_pages").join(MARK_DIR);
    let to = root_dir.join(MARK_DIR);
    std::fs::create_dir_all(&to)?;
    for &(file, _, _) in MARKS {
        std::fs::copy(from.join(file), to.join(file)).map_err(|e| anyhow::anyhow!("payment mark {file}: {e}"))?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "pay_test.rs"]
mod pay_test;
