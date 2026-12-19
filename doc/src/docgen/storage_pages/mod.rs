//! The content of the Sync SDK page, the Storage Server page and their docs pages.
//!
//! `docgen::product_page` makes the shell of every product page. This module feeds four pages from
//! other data. The Sync SDK page gets one block for each use case, drawn as the example blocks of
//! /ui are (`docgen::example_block`). The Storage Server page is short: a few sentences about what
//! it is, the download buttons, and a showcase of AzCtl with its pictures and commands. The long
//! material of both products is on their docs pages (`/storage/docs`, `/sdk/docs`, see `docs`).
//! None of these pages carries a status label: the beta bar of the product is the status.

use crate::docgen::example_block::esc;
use crate::l10n;

pub mod ci_prices;
pub mod docs;
pub mod downloads;
pub mod pay;
pub mod sdk;
pub mod server;

use super::example_block::{self, Example};
use super::product_page::{self, Feature};
use super::site_map::{Product, SiteMap};
use super::sync_sdk::{self, Snippets};
use crate::api::Installation;
use std::path::Path;

/// Writes the numbers of a page in the format of its language: an element with `data-num` (the value), `data-d` (the digits
/// after the point) and `data-kind="eur"` for an amount in euros. The HTML holds the English ("1.49", "€ 0.00025"); a page in
/// another language gets "1,49" and "0,00025 €" from `Intl.NumberFormat`, and again when the language changes (`azlin:i18n`).
pub static NUMBERS_SCRIPT: &str = "(function () {
  function fmt() {
    var lang = document.documentElement.lang || 'en';
    var en = lang.indexOf('en') === 0;
    var all = document.querySelectorAll('[data-num]');
    for (var i = 0; i < all.length; i++) {
      var el = all[i];
      if (!el.hasAttribute('data-en')) el.setAttribute('data-en', el.textContent);
      if (en) { el.textContent = el.getAttribute('data-en'); continue; }
      var d = +(el.getAttribute('data-d') || 0);
      var o = { minimumFractionDigits: d, maximumFractionDigits: d };
      if (el.getAttribute('data-kind') === 'eur') { o.style = 'currency'; o.currency = 'EUR'; }
      el.textContent = new Intl.NumberFormat(lang, o).format(parseFloat(el.getAttribute('data-num')));
    }
  }
  fmt();
  document.addEventListener('azlin:i18n', fmt);
})();
";

/// The id of the Sync SDK in the site map.
pub const SDK_PRODUCT: &str = "sdk";

/// The id of the Storage Server in the site map.
pub const SERVER_PRODUCT: &str = "storage";

static CSS: &str = include_str!("../../../storage_pages/storage-pages.css");

/// Stylesheet link loaded in `<head>` on `/sdk`, `/storage` and `/ci` (its prices).
const STORAGE_CSS_LINK: &str = "<link rel=\"stylesheet\" href=\"/storage-pages.css\">";

/// The plans of `storage.azlin.io`: `(size, price by the month in EUR)`. They are the signed price
/// ladder of the storage server, the one the owner decided on 2026-10-15 (`azlin-proto`, seed
/// `decided`). A plan is one size with one price. Nothing else is billed. The page shows the
/// monthly prices only: the yearly ones are lower and need not be on the page.
static SDK_PLANS: &[(&str, &str)] = &[
    ("100 GB", "1.49"),
    ("200 GB", "2.49"),
    ("500 GB", "5.49"),
    ("1 TB", "5.99"),
    ("2 TB", "11.99"),
    ("5 TB", "28.99"),
    ("10 TB", "56.99"),
    ("20 TB", "109.99"),
];

/// The two sizes above the ladder. They are shown greyed out, with an asterisk, and say "on request"
/// where the others show a price: 80 % of the bytes are on tape, the tape is rented from a third
/// party, and no price is public before that party has been asked (owner, 2026-12-10). No number
/// stands for these two sizes anywhere on the site.
static SDK_BIG_PLANS: &[(&str, &str)] = &[("100 TB", "on request"), ("200 TB", "on request")];

/// The note under the plans that the asterisk of the big sizes points to.
const SDK_BIG_PLANS_NOTE: &str = "* uses 80% tape storage, on request only";

/// The name of the box of the plans, for a reader of a screen.
const SDK_PRICE_LABEL: &str = "storage.azlin.io plans and prices";

/// The unit under the head of the box of the plans.
const SDK_PRICE_UNIT: &str = "€ / mo";

/// The name of the section of the use cases, for a reader of a screen.
const SDK_USE_CASES_LABEL: &str = "Use cases";

/// The heading of the prices on the Storage Server page.
const SERVER_PRICES_TITLE: &str = "Prices";

/// The words of the button of the Sync SDK page that leads to its docs page.
const SDK_DOCS_BUTTON: &str = "Documentation";

/// The words of the second button of the Storage Server page, the one that leads to the releases of the ISO.
pub const ISO_RELEASES_LABEL: &str = "ISO Releases";

/// The key of a text of the page of the Sync SDK.
fn sdk_key(what: &str) -> String {
    product_page::page_key(SDK_PRODUCT, what)
}

/// The key of the title or of the sentence of a use case of the Sync SDK.
fn use_case_key(id: &str, what: &str) -> String {
    product_page::page_key(SDK_PRODUCT, &format!("uc-{id}-{what}"))
}

/// The words of the Storage Server page and of the Sync SDK page with their keys, as `azul-doc l10n sync-mirrors` writes them
/// to `doc/l10n/en/products.ftl`. The pages of the docs, the releases and the tools are not here: they are English.
pub fn mirror_entries() -> Vec<(String, String)> {
    let mut out = Vec::new();
    if let Ok(content) = server::Content::parse(&server::content_text()) {
        out.push((product_page::page_key(SERVER_PRODUCT, "intro"), content.hero.text.clone()));
        if let Some(first) = content.download.first() {
            out.push((product_page::page_key(SERVER_PRODUCT, "btn-1"), first.label.clone()));
        }
        out.push((product_page::page_key(SERVER_PRODUCT, "btn-2"), ISO_RELEASES_LABEL.to_string()));
        out.push((product_page::page_key(SERVER_PRODUCT, "downloads"), downloads::DOWNLOADS_LABEL.to_string()));
        out.push((product_page::page_key(SERVER_PRODUCT, "prices"), SERVER_PRICES_TITLE.to_string()));
        for (index, feature) in content.showcase_features(&|_| String::new()).iter().enumerate() {
            product_page::feature_entries(&product_page::feature_key(SERVER_PRODUCT, index), feature, &mut out);
        }
    }
    out.push((sdk_key("btn-1"), SDK_DOCS_BUTTON.to_string()));
    out.push((sdk_key("price-label"), SDK_PRICE_LABEL.to_string()));
    out.push((sdk_key("price-unit"), SDK_PRICE_UNIT.to_string()));
    out.push((sdk_key("price-on-request"), SDK_BIG_PLANS[0].1.to_string()));
    out.push((sdk_key("price-note"), SDK_BIG_PLANS_NOTE.to_string()));
    out.push((sdk_key("use-cases"), SDK_USE_CASES_LABEL.to_string()));
    out.extend(pay::mirror_entries());
    out.extend(ci_prices::mirror_entries());
    if let Ok(snippets) = sync_sdk::embedded() {
        for case in &snippets.cases {
            out.push((use_case_key(&case.id, "name"), case.title.clone()));
            if !case.text.is_empty() {
                out.push((use_case_key(&case.id, "text"), case.text.clone()));
            }
        }
    }
    out
}

/// The ids of the language tabs of the UI Framework page, the dialects of a group included.
///
/// Both pages use the same picker. A language that the picker shows and that has no printer would
/// leave its tab without an example, so [`extend`] fails on it.
pub fn picker_ids(installation: &Installation) -> Vec<String> {
    let mut ids = Vec::new();
    let order: Vec<String> = if installation.tab_order.is_empty() {
        super::SHIPPED_LANGUAGES.iter().map(|s| s.to_string()).collect()
    } else {
        installation.tab_order.clone()
    };
    for lang in order.iter().filter(|l| super::is_frontpage_language(l)) {
        if let Some(dialect) = installation.dialects.get(lang) {
            ids.extend(dialect.variants.keys().cloned());
        } else if installation
            .languages
            .get(lang)
            .is_some_and(|c| c.dialect_of.is_none())
        {
            ids.push(lang.clone());
        }
    }
    ids
}

/// Fails when the picker shows a language that has no printer.
pub fn check_languages(installation: &Installation) -> Result<(), String> {
    let missing: Vec<String> = picker_ids(installation)
        .into_iter()
        .filter(|id| sync_sdk::lang::by_id(id).is_none())
        .collect();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "the language bar shows {missing:?}, and the Sync SDK page has no printer for it. \
             Add one in docgen/sync_sdk/lang or take the language off the bar."
        ))
    }
}

/// The use cases in one masonry (the shared `.masonry` of flora.css): two columns from 650px and one on a
/// phone, each use case as high as its own text and code. The code column is the same component as on `/ui`: its language buttons and the
/// id of its panel are what the shared language picker updates. A block without a real example has
/// no code box.
pub fn sdk_use_cases_html(snippets: &Snippets, examples: &[Example], tabs: &str) -> String {
    let blocks = sdk::blocks(snippets, examples, tabs);
    if blocks.is_empty() {
        return String::new();
    }
    let mut cells = String::new();
    for block in blocks {
        // the sentence under the title, for a use case that has one
        let text = if block.text.is_empty() {
            String::new()
        } else {
            format!(
                "<div class=\"description\">\n<p>{}</p>\n</div>\n",
                l10n::mirror(&use_case_key(&block.id, "text"), &block.text)
            )
        };
        let name = l10n::mirror(&use_case_key(&block.id, "name"), &block.name);
        cells.push_str(&format!(
            "<article class=\"sdk-use-case\" aria-label=\"{name}\">\n\
             <div class=\"feature-intro\">\n\
             <h2 class=\"feature-title\">{name}</h2>\n\
             {text}</div>\n",
        ));
        if let Some(code) = block.code {
            cells.push_str(&format!("<div class=\"feature-code\">\n{code}\n</div>\n"));
        }
        cells.push_str("</article>\n");
    }
    format!(
        "<section class=\"pf-section sdk-use-cases\" aria-label=\"{label}\">\n\
         <div class=\"container\">\n<div class=\"sdk-use-case-grid masonry\">\n{cells}</div>\n\
         </div>\n</section>\n",
        label = l10n::mirror(&sdk_key("use-cases"), SDK_USE_CASES_LABEL),
    )
}

/// The page of the Sync SDK: the blocks that say what it is (`features`, from
/// `doc/product_pages.toml`), then the use cases. Every use case has an example
/// (`sdk::real_examples`) and shows it with the tabs of all languages.
#[cfg(test)]
pub fn sdk_page(
    product: &Product,
    snippets: &Snippets,
    installation: &Installation,
    features: &[Feature],
) -> Result<String, String> {
    sdk_page_with(product, snippets, installation, features, &sdk::real_examples())
}

/// [`sdk_page`] with the examples given, so that a test can show a block that has code.
#[cfg(test)]
pub fn sdk_page_with(
    product: &Product,
    snippets: &Snippets,
    installation: &Installation,
    features: &[Feature],
    examples: &[Example],
) -> Result<String, String> {
    sdk_page_full(product, snippets, installation, None, None, features, examples)
}

/// The right column of the top band of `/sdk`: the box of the prices, and under it the small box with the buy button and the
/// marks of the payment methods (`pay`), once storage is sold through a link.
pub fn sdk_pricing_column_html(links: &pay::Links) -> String {
    format!("<div class=\"sdk-price-col\">\n{}{}</div>\n", sdk_pricing_box_html(), pay::storage_buy_html(links))
}

/// The box of the prices on `/sdk`: the monthly prices of the plans of `storage.azlin.io`, the
/// two big sizes greyed out with an asterisk and "on request" in place of a price.
pub fn sdk_pricing_box_html() -> String {
    let mut cells = String::new();
    for &(size, monthly) in SDK_PLANS {
        cells.push_str(&format!(
            "<div class=\"sdk-price-tier\">\
             <span class=\"sdk-price-cap\">{}</span>\
             <span class=\"sdk-price-mo\" data-num=\"{monthly}\" data-d=\"2\">{}</span>\
             </div>\n",
            esc(size),
            esc(monthly),
        ));
    }
    for &(size, monthly) in SDK_BIG_PLANS {
        cells.push_str(&format!(
            "<div class=\"sdk-price-tier sdk-price-off\">\
             <span class=\"sdk-price-cap\">{}*</span>\
             <span class=\"sdk-price-mo\">{}</span>\
             </div>\n",
            esc(size),
            l10n::mirror(&sdk_key("price-on-request"), monthly),
        ));
    }
    format!(
        "<aside class=\"sdk-price-box\" aria-label=\"{label}\">\n\
         <div class=\"sdk-price-head\">\
         <span class=\"sdk-price-host\" data-i18n-en>storage.azlin.io</span>\
         <span class=\"sdk-price-meta\">{unit}</span>\
         </div>\n\
         <div class=\"sdk-price-section\">\
         <div class=\"sdk-price-grid\">\n{cells}</div>\n\
         <p class=\"sdk-price-note\">{note}</p>\
         </div>\n\
         </aside>\n",
        note = l10n::mirror(&sdk_key("price-note"), SDK_BIG_PLANS_NOTE),
        label = l10n::mirror(&sdk_key("price-label"), SDK_PRICE_LABEL),
        unit = l10n::mirror(&sdk_key("price-unit"), SDK_PRICE_UNIT),
    )
}

/// [`sdk_page_with`] with the headline of the page (the title in the band in place of the product
/// name) and its intro: what the Sync SDK is, directly under the title.
pub fn sdk_page_full(
    product: &Product,
    snippets: &Snippets,
    installation: &Installation,
    headline: Option<&str>,
    intro: Option<&str>,
    features: &[Feature],
    examples: &[Example],
) -> Result<String, String> {
    let tabs = super::generate_language_tabs_html(installation);
    let about = product_page::feature_sections_html(features, "About");
    let data = sdk::examples_for_page(snippets, examples);
    // the button to the docs page, where everything that is not on this page is
    let docs_button = docs::href_of(product, docs::SDK_DOCS_PAGE)
        .map(|href| {
            format!(
                "<p class=\"app-actions\"><a class=\"btn btn-primary\" href=\"{}\">{}</a></p>\n",
                esc(&href),
                l10n::mirror(&sdk_key("btn-1"), SDK_DOCS_BUTTON)
            )
        })
        .unwrap_or_default();
    let main = format!(
        "{hero}{about}{blocks}{picker}\n{script}\n<script>\n{NUMBERS_SCRIPT}</script>\n{prism}\n{closing}",
        hero = product_page::top_html_with_media_html(
            &product_page::headline_html(product, headline),
            intro.map(|intro| product_page::intro_token(&product.id, intro)).as_deref(),
            &docs_button,
            "",
            &sdk_pricing_column_html(&pay::links()?),
        ),
        blocks = sdk_use_cases_html(snippets, examples, &tabs),
        picker = super::get_language_picker_script(),
        script = example_block::script_html(
            &example_block::examples_json(&data),
            &super::generate_installation_json(installation, "", "", false),
        ),
        prism = super::get_prism_script(),
        closing = product_page::closing_band_slot(&product.id),
    );
    Ok(product_page::shell_with_head_html(
        &product_page::page_title_html(product),
        &product.accent,
        &product.id,
        &main,
        STORAGE_CSS_LINK,
    ))
}

/// The top of the Storage Server page: the title, a few plain sentences, the buttons (`Download`,
/// which leads to the page of the tool, and `ISO Releases`) and, beside them, the hero picture (AzCtl on a desktop, AzDrive on a phone).
fn server_hero_html(product: &Product, content: &server::Content, releases_path: &str) -> String {
    let tool_path = super::tool_pages::path_of(&product.id).unwrap_or_default();
    let buttons = downloads::server_hero_buttons_html(
        &content.downloads,
        &content.download,
        &tool_path,
        ISO_RELEASES_LABEL,
        releases_path,
    );
    product_page::top_html_with_media_html(
        &product_page::headline_html(product, product_page::headline_of(&product.id).as_deref()),
        Some(product_page::intro_token(&product.id, &content.hero.text).as_str()),
        &buttons,
        "",
        &product_page::hero_picture_slot(&product.id),
    )
}

/// The prices of `storage.azlin.io` on the Storage Server page: the box of the plans of `/sdk`, under a heading.
pub fn server_prices_html() -> String {
    format!(
        "<section class=\"pf-section storage-prices\" id=\"prices\" aria-labelledby=\"storage-prices-title\">\n\
         <div class=\"container\">\n\
         <h2 id=\"storage-prices-title\">{title}</h2>\n\
         {plans}\
         </div>\n</section>\n",
        title = l10n::mirror(&product_page::page_key(SERVER_PRODUCT, "prices"), SERVER_PRICES_TITLE),
        plans = sdk_pricing_box_html(),
    )
}

/// The page of the Storage Server: the title with a few sentences and the download buttons, then
/// the showcase of AzCtl. `releases_path` is the address of the releases page.
pub fn server_page(product: &Product, content: &server::Content, releases_path: &str) -> String {
    let features = content.showcase_features_with_output(&|commands, output| {
        example_block::commands_output_column_html(commands, output)
    });
    let main = format!(
        "{hero}{blocks}\n{prices}<script>\n{NUMBERS_SCRIPT}</script>\n{closing}",
        hero = server_hero_html(product, content, releases_path),
        closing = product_page::closing_band_slot(&product.id),
        blocks = product_page::feature_sections_html(&features, "AzCtl"),
        prices = server_prices_html(),
    );
    product_page::shell_with_head_html(
        &product_page::page_title_html(product),
        &product.accent,
        &product.id,
        &main,
        STORAGE_CSS_LINK,
    )
}

/// Puts the pages of this module into the list of pages that `product_page::pages` made: a page
/// that is there is replaced, a page that is not is added.
pub fn extend(
    pages: Vec<(String, String)>,
    map: &SiteMap,
    installation: &Installation,
) -> Result<Vec<(String, String)>, String> {
    let snippets = sync_sdk::embedded()?;
    let content = server::Content::parse(&server::content_text())?;
    let sdk_data = product_page::embedded().into_iter().find(|page| page.product == SDK_PRODUCT);
    let mut about: Vec<Feature> = sdk_data.as_ref().map(|page| page.features.clone()).unwrap_or_default();
    for (index, feature) in about.iter_mut().enumerate() {
        feature.key = Some(product_page::feature_key(SDK_PRODUCT, index));
    }
    let headline: Option<String> = product_page::headline_of(SDK_PRODUCT);
    let intro: Option<String> = sdk_data.and_then(|page| page.intro);
    let mut mine: Vec<(String, String)> = Vec::new();
    for (id, page) in [
        (SDK_PRODUCT, None),
        (SERVER_PRODUCT, Some(&content)),
    ] {
        let product = map
            .product(id)
            .ok_or_else(|| format!("the site map has no product `{id}`"))?;
        let home = product
            .pages()
            .next()
            .ok_or_else(|| format!("the product `{id}` has no page"))?;
        let html = match page {
            None => sdk_page_full(
                product,
                &snippets,
                installation,
                headline.as_deref(),
                intro.as_deref(),
                &about,
                &sdk::real_examples(),
            )?,
            Some(content) => server_page(
                product,
                content,
                &docs::href_of(product, docs::STORAGE_RELEASES_PAGE)?,
            ),
        };
        mine.push((home.path().trim_matches('/').to_string(), html));
    }
    // the storage releases page (carries the Documentation link and the tiles of every download)
    if let Some(storage) = map.product(SERVER_PRODUCT) {
        let releases_href = docs::href_of(storage, docs::STORAGE_RELEASES_PAGE)?;
        let docs_href = docs::href_of(storage, docs::STORAGE_DOCS_PAGE)?;
        mine.push((
            releases_href.trim_matches('/').to_string(),
            docs::storage_releases_page(storage, &content, &docs_href),
        ));
    }
    // the docs pages: the long material of the two products
    mine.extend(docs::pages(map, &content)?);
    let mut out: Vec<(String, String)> = Vec::new();
    for (path, html) in pages {
        if mine.iter().any(|(m, _)| *m == path) {
            continue;
        }
        // the page of CI gets its prices and the estimator as the first section under the top band
        if path == ci_prices::CI_PRODUCT {
            out.push((path, ci_prices::insert(&html, STORAGE_CSS_LINK)?));
        } else {
            out.push((path, html));
        }
    }
    out.extend(mine);
    Ok(out)
}

/// Writes the stylesheet, the script and the pictures next to the pages.
pub fn write_assets(project_root: &Path, root_dir: &Path) -> anyhow::Result<()> {
    use std::fs;
    fs::write(
        root_dir.join("storage-pages.css"),
        &*crate::live_templates::data("storage_pages/storage-pages.css", CSS),
    )?;
    let content = server::Content::parse(&server::content_text()).map_err(anyhow::Error::msg)?;
    let from = project_root.join("doc").join("storage_pages").join("img");
    let to = root_dir.join(server::IMAGE_DIR);
    fs::create_dir_all(&to)?;
    for picture in &content.pictures {
        fs::copy(from.join(&picture.file), to.join(&picture.file))
            .map_err(|e| anyhow::anyhow!("picture {}: {e}", picture.file))?;
    }
    pay::write_assets(project_root, root_dir)
}

#[cfg(test)]
#[path = "mod_test.rs"]
mod mod_test;
