//! The buy button of a price list ("Buy storage" under the prices on /sdk, "Buy CI credits" under the prices on /ci) and the
//! marks of the payment methods beside it.
//!
//! A button links to a Stripe Payment Link, a checkout page that Stripe hosts: the site holds no key and no server code. The
//! links are in `doc/payment_links.toml`. While the link of a price list is empty the page shows the prices only: no button
//! and no mark of a payment method, because nothing is sold there yet. A link that is set brings both.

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
const PAY_METHODS: &str = "Accepted payment methods";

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
        ("pay-methods", PAY_METHODS),
    ]
    .iter()
    .map(|(k, v)| (key(k), v.to_string()))
    .collect()
}

/// The marks of the payment methods, as the items of a list.
fn marks_html() -> String {
    let mut marks = String::new();
    for &(file, name, width) in MARKS {
        let (class, width, height) = match FRAMED.iter().find(|(f, _)| *f == file) {
            Some(&(_, framed)) => (" class=\"sdk-pay-framed\"", framed * FRAMED_HEIGHT / 32, FRAMED_HEIGHT),
            None => ("", width * MARK_HEIGHT / 24, MARK_HEIGHT),
        };
        marks.push_str(&format!(
            "<li{class}><img src=\"/{MARK_DIR}/{file}\" alt=\"{name}\" width=\"{width}\" height=\"{height}\"></li>"
        ));
    }
    marks.push_str(&format!("<li class=\"sdk-pay-word\">{SEPA}</li>"));
    marks
}

/// The height of a mark on its chip, and of a mark that brings its own frame, in px.
pub const MARK_HEIGHT: u32 = 14;
pub const FRAMED_HEIGHT: u32 = 20;

/// The small box under a price list: the buy button and the marks of the payment methods. Empty while `link` is empty.
fn buy_box_html(link: &str, label_key: &str, label: &str) -> String {
    if link.is_empty() {
        return String::new();
    }
    format!(
        "<aside class=\"sdk-price-box sdk-buy\" aria-label=\"{methods}\">\n\
         <div class=\"sdk-price-section sdk-buy-row\">\
         <a class=\"btn btn-primary sdk-buy-btn\" href=\"{href}\" rel=\"noopener\">{label}</a>\
         <ul class=\"sdk-pay-marks\" data-i18n-en>{marks}</ul>\
         </div>\n\
         </aside>\n",
        href = esc(link),
        label = l10n::mirror(&key(label_key), label),
        methods = l10n::mirror(&key("pay-methods"), PAY_METHODS),
        marks = marks_html(),
    )
}

/// The box under the prices of /sdk: `Buy storage`.
pub fn storage_buy_html(links: &Links) -> String {
    buy_box_html(&links.storage, "buy-storage", BUY_STORAGE)
}

/// The box under the prices of /ci: `Buy CI credits`.
pub fn ci_buy_html(links: &Links) -> String {
    buy_box_html(&links.ci_credits, "buy-ci", BUY_CI)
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
