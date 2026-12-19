//! The prices of WASM CI and the estimator, the first section under the top band of /ci.
//!
//! CI is sold at cost: the price of a vCPU-minute is what our servers cost, shared out at a stated use. The estimator runs in
//! the page (plain JavaScript, no request): builds per month, minutes per build on GitHub today, vCPUs and the gigabytes of
//! logs and artifacts give our cost with the measured speed-up of the cache, the cost of the same minutes at eight other rows of runners,
//! and the Drive plan for the logs and artifacts. Every price is net (EU businesses, reverse charge).

use super::SDK_PLANS;
use crate::docgen::example_block::esc;
use crate::docgen::product_page;
use crate::l10n;

/// The id of WASM CI in the site map.
pub const CI_PRODUCT: &str = "ci";

/// The name of the product in the head of the card of the prices, as the site map has it.
const PRODUCT_NAME: &str = "WASM CI";

/// The anchor of the section.
pub const ANCHOR: &str = "prices";

// ---- the cost basis ------------------------------------------------------------------------------------------------------

/// The net price of one server a month in EUR: Worldstream Performance VPS (vps1: 8 vCPU, 16 GB, 77 GB), EUR 51.32 a month
/// including 19 % VAT, so 43.13 net (owner, 2026-12-17). vps2 (8 vCPU, 16 GB, 97 GB) is taken at the same price.
pub const SERVER_EUR_MONTH: f64 = 43.13;

/// The vCPUs of one server.
pub const SERVER_VCPUS: u32 = 8;

/// The minutes of a month: 30 days.
pub const MONTH_MINUTES: u32 = 43_200;

/// The use the price is computed at, in percent: half of every vCPU-minute is sold.
pub const UTILISATION_PERCENT: u32 = 50;

/// EUR per vCPU-minute, rounded up to the shown digits: 43.13 / (8 x 43,200 x 0.5) = 0.0002496.
pub const EUR_PER_VCPU_MINUTE: f64 = 0.00025;

/// The VAT the storage prices of /sdk include: the estimator shows them net.
pub const VAT_PERCENT: f64 = 19.0;

// ---- the measured speed-up -----------------------------------------------------------------------------------------------

/// The lower end: azci run 49382620914 (2026-12-15, ubuntu-22.04, 4 cpus), four jobs on one machine with a warm cache in
/// 583.0 s against GitHub's slowest job of the same pipeline, 918 s: 918 / 583.0 = 1.57.
pub const SPEEDUP_LOW: f64 = 1.57;

/// The upper end: PULL3C, a build of 18.4 s with the cache against a plain build of 55.2 s: 3.0 (PULL4: 19.0 s, 93 of 93 hits,
/// 2.9).
pub const SPEEDUP_HIGH: f64 = 3.0;

// ---- the other forges ----------------------------------------------------------------------------------------------------

/// USD per EUR: the ECB reference rate of 14 December 2026,
/// https://www.ecb.europa.eu/stats/exchange/eurofxref/shared/pdf/2026/12/20261214.pdf
pub const USD_PER_EUR: f64 = 1.0754;

/// The runner sizes a price row gives, in vCPUs. A build of `v` vCPUs takes the smallest size of at least `v`; above the
/// largest, the price of the largest grows with the vCPUs.
pub const SIZES: [u32; 4] = [2, 4, 8, 16];

/// One row of the other forges: the list price of a Linux x86-64 runner of each of [`SIZES`] in USD a minute.
#[derive(Debug, Clone, Copy)]
pub struct Forge {
    pub name: &'static str,
    pub usd_per_minute: [f64; 4],
    /// RunsOn: the AWS runner, plus the licence and the control plane ([`RUNS_ON`]). Its name is a word with a key.
    pub runs_on: bool,
}

const fn flat(usd_per_vcpu_minute: f64) -> [f64; 4] {
    [usd_per_vcpu_minute * 2.0, usd_per_vcpu_minute * 4.0, usd_per_vcpu_minute * 8.0, usd_per_vcpu_minute * 16.0]
}

/// The list prices of the other forges, read 2026-12-19. Every row prices the same minutes as the input: no row assumes a
/// speed of its own.
/// - GitHub Actions: 2-core 0.006, 4-core 0.012, 8-core 0.022, 16-core 0.042 USD a minute,
///   https://docs.github.com/en/billing/reference/actions-runner-pricing
/// - GitLab SaaS: 10 USD per 1,000 compute minutes, small runner (2 vCPU) cost factor 1, https://about.gitlab.com/pricing/ and
///   https://docs.gitlab.com/ci/pipelines/compute_minutes/
/// - Bitbucket Pipelines: 10 USD per 1,000 build minutes, a 2x step (4 cores) counts 2 minutes a minute,
///   https://www.atlassian.com/software/bitbucket/pricing and https://bitbucket.org/product/en/features/pipelines
/// - CircleCI: Docker medium (2 vCPU) 10 credits a minute, 15 USD per 25,000 credits, https://circleci.com/pricing/
/// - Buildkite hosted agents: Linux 0.004 USD per vCPU-minute, https://buildkite.com/platform/pipelines/hosting-options/linux-hosted-agents/
/// - Ubicloud: Standard 0.0012 / 0.0025 / 0.0050 / 0.0100, Premium 0.0020 / 0.0040 / 0.0080 / 0.0160 USD a minute for 2 / 4 / 8 / 16
///   vCPU, https://www.ubicloud.com/use-cases/github-actions (official page, 2026-12-19, pasted by the owner)
/// - RunsOn: AWS us-east-1 spot runner 0.0009 / 0.0017 / 0.0022 / 0.0048 USD a minute for 2 / 4 / 8 / 16 cpu, plus licence and
///   control plane ([`RUNS_ON`]), https://runs-on.com/pricing/ (official page, 2026-12-19, pasted by the owner)
pub static FORGES: &[Forge] = &[
    Forge { name: "GitHub Actions", usd_per_minute: [0.006, 0.012, 0.022, 0.042], runs_on: false },
    Forge { name: "GitLab SaaS", usd_per_minute: flat(0.010 / 2.0), runs_on: false },
    Forge { name: "Bitbucket Pipelines", usd_per_minute: flat(0.010 * 2.0 / 4.0), runs_on: false },
    Forge { name: "CircleCI", usd_per_minute: flat(10.0 * 15.0 / 25_000.0 / 2.0), runs_on: false },
    Forge { name: "Buildkite", usd_per_minute: flat(0.004), runs_on: false },
    Forge { name: "Ubicloud Standard", usd_per_minute: [0.0012, 0.0025, 0.0050, 0.0100], runs_on: false },
    Forge { name: "Ubicloud Premium", usd_per_minute: [0.0020, 0.0040, 0.0080, 0.0160], runs_on: false },
    Forge { name: "RunsOn", usd_per_minute: [0.0009, 0.0017, 0.0022, 0.0048], runs_on: true },
];

/// What RunsOn adds to the AWS runner (https://runs-on.com/pricing/, 2026-12-19).
pub struct RunsOn {
    /// The licence by launches a month (one launch per job): `(launches below, USD a year)`, the last tier has no upper end.
    pub licence: [(f64, f64); 4],
    /// The AWS control plane, USD a month.
    pub control_plane_usd_month: f64,
    /// Each job is billed 30 seconds more than it runs, and at least one minute (the setup of RunsOn's own example).
    pub extra_minutes_per_job: f64,
    pub min_minutes_per_job: f64,
}

pub static RUNS_ON: RunsOn = RunsOn {
    licence: [(50_000.0, 350.0), (200_000.0, 1_050.0), (500_000.0, 2_100.0), (f64::INFINITY, 4_200.0)],
    control_plane_usd_month: 7.02,
    extra_minutes_per_job: 0.5,
    min_minutes_per_job: 1.0,
};

/// The price of a runner of `vcpus` in USD a minute: the smallest size of at least `vcpus`, or the largest grown with the vCPUs.
pub fn usd_per_minute(forge: &Forge, vcpus: f64) -> f64 {
    for (i, size) in SIZES.iter().enumerate() {
        if vcpus <= f64::from(*size) {
            return forge.usd_per_minute[i];
        }
    }
    forge.usd_per_minute[3] * vcpus / f64::from(SIZES[3])
}

/// A month at `forge` in USD: `builds` builds (jobs) of `minutes` minutes on `vcpus` vCPUs. The script of the page does the same.
pub fn month_usd(forge: &Forge, builds: f64, minutes: f64, vcpus: f64) -> f64 {
    let price = usd_per_minute(forge, vcpus);
    if !forge.runs_on {
        return builds * minutes * price;
    }
    let billed = (minutes + RUNS_ON.extra_minutes_per_job).max(RUNS_ON.min_minutes_per_job);
    let licence = RUNS_ON.licence.iter().find(|(below, _)| builds < *below).map_or(0.0, |(_, year)| year / 12.0);
    builds * billed * price + licence + RUNS_ON.control_plane_usd_month
}

/// The values the estimator starts with.
pub const START_BUILDS: u32 = 400;
pub const START_MINUTES: u32 = 12;
pub const START_VCPUS: u32 = 4;
pub const START_GB: u32 = 50;

// ---- the words -----------------------------------------------------------------------------------------------------------

/// The words of the section, in their data file: the English of the keys `pp-ci-<key>`.
static WORDS_TOML: &str = include_str!("../../../storage_pages/ci_prices.toml");

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct WordsFile {
    word: Vec<Word>,
}

/// One word of the data file: its key within the section and its English.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Word {
    pub(crate) key: String,
    pub(crate) text: String,
}

/// The words of the data file, in its order. The file is part of the build, so a broken file is a broken build.
pub(crate) fn words() -> Vec<Word> {
    toml::from_str::<WordsFile>(WORDS_TOML).unwrap_or_else(|e| panic!("storage_pages/ci_prices.toml: {e}")).word
}

fn key(what: &str) -> String {
    product_page::page_key(CI_PRODUCT, what)
}

fn word(what: &str) -> String {
    let english = words().into_iter().find(|w| w.key == what).map(|w| w.text).unwrap_or_else(|| panic!("no word `{what}`"));
    l10n::mirror(&key(what), &english)
}

/// The words of the section with their keys, for `doc/l10n/en/products.ftl`.
pub fn mirror_entries() -> Vec<(String, String)> {
    words().into_iter().map(|w| (key(&w.key), w.text)).collect()
}

/// The size of a plan of /sdk in GB: "500 GB" is 500, "1 TB" is 1000.
fn plan_gb(size: &str) -> Option<f64> {
    let (number, unit) = size.split_once(' ')?;
    let number: f64 = number.parse().ok()?;
    match unit {
        "GB" => Some(number),
        "TB" => Some(number * 1000.0),
        _ => None,
    }
}

/// The plans of /sdk as `[gb, net EUR a month]`, smallest first.
pub fn plans_net() -> Vec<(f64, f64)> {
    SDK_PLANS
        .iter()
        .filter_map(|&(size, gross)| {
            let gross: f64 = gross.parse().ok()?;
            Some((plan_gb(size)?, (gross * 100.0 / (100.0 + VAT_PERCENT) * 100.0).round() / 100.0))
        })
        .collect()
}

/// The data of the script, as JSON.
fn data_json() -> String {
    let plans: Vec<String> = plans_net().iter().map(|(gb, eur)| format!("[{gb},{eur}]")).collect();
    let forges: Vec<String> = FORGES
        .iter()
        .map(|f| {
            let eur: Vec<String> = f.usd_per_minute.iter().map(|usd| format!("{}", usd / USD_PER_EUR)).collect();
            format!("{{\"s\":[{}],\"ro\":{}}}", eur.join(","), f.runs_on)
        })
        .collect();
    let licence: Vec<String> = RUNS_ON
        .licence
        .iter()
        .map(|(below, year)| format!("[{},{}]", if below.is_finite() { format!("{below}") } else { "1e300".into() }, year / 12.0 / USD_PER_EUR))
        .collect();
    let sizes: Vec<String> = SIZES.iter().map(u32::to_string).collect();
    format!(
        "{{\"rate\":{EUR_PER_VCPU_MINUTE},\"lo\":{SPEEDUP_LOW},\"hi\":{SPEEDUP_HIGH},\"plans\":[{}],\"sizes\":[{}],\"forges\":[{}],\
         \"ro\":{{\"lic\":[{}],\"cp\":{},\"extra\":{},\"min\":{}}}}}",
        plans.join(","),
        sizes.join(","),
        forges.join(","),
        licence.join(","),
        RUNS_ON.control_plane_usd_month / USD_PER_EUR,
        RUNS_ON.extra_minutes_per_job,
        RUNS_ON.min_minutes_per_job,
    )
}

/// The formula of the price, in one line, as HTML: the numbers carry `data-num` for the format of the language of the page.
pub fn formula() -> String {
    format!(
        "{} ÷ ({SERVER_VCPUS} vCPU × {} min × {UTILISATION_PERCENT} %) = {}",
        eur_html(SERVER_EUR_MONTH, 2),
        format!("<span data-num=\"{MONTH_MINUTES}\" data-d=\"0\">{}</span>", group(MONTH_MINUTES)),
        eur_html(EUR_PER_VCPU_MINUTE, 5),
    )
}

/// An amount in euros: "€ 0.00025" in English, written in the format of the language of the page by the number script.
fn eur_html(value: f64, digits: usize) -> String {
    format!("<span data-num=\"{value}\" data-d=\"{digits}\" data-kind=\"eur\">€ {value:.digits$}</span>")
}

/// `43200` as `43,200`.
fn group(n: u32) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn input_html(id: &str, what: &str, value: u32, max: u32) -> String {
    format!(
        "<label class=\"ci-est-in\"><span>{}</span>\
         <input type=\"number\" id=\"{id}\" min=\"1\" max=\"{max}\" step=\"1\" value=\"{value}\" inputmode=\"numeric\"></label>\n",
        word(what)
    )
}

fn row_html(label_html: &str, out_id: &str) -> String {
    format!("<tr><th scope=\"row\">{label_html}</th><td><output id=\"{out_id}\" translate=\"no\"></output></td></tr>\n")
}

/// The card of the prices: the price of a runner of each of [`SIZES`] a minute, in two columns, in the box of the plans of
/// /sdk. Under the cells stand the price of one vCPU-minute and the formula it comes from.
pub fn price_card_html() -> String {
    let mut cells = String::new();
    for size in SIZES {
        cells.push_str(&format!(
            "<div class=\"sdk-price-tier\"><span class=\"sdk-price-cap\" translate=\"no\">{size} <span>{}</span></span>\
             <span class=\"sdk-price-mo\" translate=\"no\">{}</span></div>\n",
            word("vcpu"),
            eur_html(EUR_PER_VCPU_MINUTE * f64::from(size), 4),
        ));
    }
    format!(
        "<aside class=\"sdk-price-box ci-price-box\" aria-labelledby=\"ci-prices-title\">\n\
         <div class=\"sdk-price-head\">\
         <span class=\"sdk-price-host\">{name}</span>\
         <span class=\"sdk-price-meta\">{per_min}</span>\
         </div>\n\
         <div class=\"sdk-price-section\">\
         <div class=\"sdk-price-grid\">\n{cells}</div>\n\
         <p class=\"sdk-price-note ci-price-main\"><span class=\"ci-price-num\" translate=\"no\">{price}</span> {unit}</p>\
         <p class=\"sdk-price-note ci-price-basis\">{basis} <code>{formula}</code></p>\
         </div>\n\
         </aside>\n",
        name = l10n::mirror(&format!("nav-product-{CI_PRODUCT}"), PRODUCT_NAME),
        per_min = word("price-per-min"),
        unit = word("price-unit"),
        basis = word("price-basis"),
        formula = formula(),
        price = eur_html(EUR_PER_VCPU_MINUTE, 5),
    )
}

/// The section: the card of the prices with the box of the buy button, the line about the Drive, then the estimator: its
/// inputs in one row, a short block of results, and the other forges folded away.
pub fn section_html() -> String {
    let mut others = String::new();
    for (i, forge) in FORGES.iter().enumerate() {
        let label = if forge.runs_on { word("est-runs-on") } else { format!("<span translate=\"no\">{}</span>", esc(forge.name)) };
        others.push_str(&row_html(&label, &format!("ci-est-f{i}")));
    }
    format!(
        "<section class=\"pf-section ci-prices\" id=\"{ANCHOR}\" aria-labelledby=\"ci-prices-title\">\n\
         <div class=\"container\">\n\
         <h2 id=\"ci-prices-title\">{title}</h2>\n\
         <p class=\"ci-price-lead\">{intro}</p>\n\
         <div class=\"ci-price-cols\">\n\
         <div class=\"ci-price-col\">\n{card}{buy}\
         <p class=\"ci-price-drive\">{drive}</p>\n\
         </div>\n\
         <div class=\"ci-est\" id=\"ci-est\">\n\
         <h3>{est_title}</h3>\n\
         <div class=\"ci-est-inputs\">\n{inputs}</div>\n\
         <table class=\"ci-est-out\">\n<tbody>\n{speed}{ours}{storage}</tbody>\n</table>\n\
         <details class=\"ci-est-more\">\n<summary>{others_title}</summary>\n\
         <table class=\"ci-est-out ci-est-others\">\n<tbody>\n{others}</tbody>\n</table>\n\
         <p class=\"ci-est-note\">{rates}</p>\n\
         </details>\n\
         <span id=\"ci-est-request\" hidden>{on_request}</span>\n\
         </div>\n\
         </div>\n</div>\n</section>\n\
         <script>\n{numbers}{script}</script>\n",
        title = word("price-title"),
        intro = word("price-intro"),
        card = price_card_html(),
        buy = super::pay::links().map(|links| super::pay::ci_buy_html(&links)).unwrap_or_default(),
        drive = word("price-drive"),
        est_title = word("est-title"),
        inputs = [
            input_html("ci-est-builds", "est-builds", START_BUILDS, 1_000_000),
            input_html("ci-est-minutes", "est-minutes", START_MINUTES, 10_000),
            input_html("ci-est-vcpus", "est-vcpus", START_VCPUS, 512),
            input_html("ci-est-gb", "est-gb", START_GB, 1_000_000),
        ]
        .concat(),
        speed = row_html(&word("est-speed"), "ci-est-speed"),
        ours = row_html(&word("est-ours"), "ci-est-ours"),
        storage = row_html(&word("est-storage"), "ci-est-storage"),
        others_title = word("est-others"),
        rates = word("est-rates"),
        on_request = word("est-on-request"),
        numbers = super::NUMBERS_SCRIPT,
        script = script(),
    )
}

/// The estimator: reads the four inputs and writes the outputs, in the language of the page.
fn script() -> String {
    format!(
        "(function () {{\n\
         var D = {data};\n\
         function v(id) {{ var x = parseFloat(document.getElementById(id).value); return isFinite(x) && x > 0 ? x : 0; }}\n\
         function put(id, text) {{ document.getElementById(id).textContent = text; }}\n\
         function run() {{\n\
           var lang = document.documentElement.lang || 'en';\n\
           var eur = new Intl.NumberFormat(lang, {{ style: 'currency', currency: 'EUR', minimumFractionDigits: 2, maximumFractionDigits: 2 }});\n\
           var num = new Intl.NumberFormat(lang, {{ maximumFractionDigits: 1 }});\n\
           var vcpuMin = v('ci-est-builds') * v('ci-est-minutes') * v('ci-est-vcpus');\n\
           var gb = v('ci-est-gb');\n\
           put('ci-est-speed', num.format(D.lo) + '× – ' + num.format(D.hi) + '×');\n\
           put('ci-est-ours', eur.format(vcpuMin / D.hi * D.rate) + ' – ' + eur.format(vcpuMin / D.lo * D.rate));\n\
           var plan = null;\n\
           for (var i = 0; i < D.plans.length; i++) {{ if (D.plans[i][0] >= gb) {{ plan = D.plans[i]; break; }} }}\n\
           put('ci-est-storage', plan ? (plan[0] >= 1000 ? num.format(plan[0] / 1000) + ' TB' : plan[0] + ' GB') + ': ' + eur.format(plan[1])\n\
             : document.getElementById('ci-est-request').textContent);\n\
           var b = v('ci-est-builds'), m = v('ci-est-minutes'), c = v('ci-est-vcpus');\n\
           for (var f = 0; f < D.forges.length; f++) {{\n\
             var F = D.forges[f], p = F.s[F.s.length - 1] * c / D.sizes[D.sizes.length - 1];\n\
             for (var k = 0; k < D.sizes.length; k++) {{ if (c <= D.sizes[k]) {{ p = F.s[k]; break; }} }}\n\
             var cost = b * m * p;\n\
             if (F.ro) {{\n\
               var lic = 0;\n\
               for (var t = 0; t < D.ro.lic.length; t++) {{ if (b < D.ro.lic[t][0]) {{ lic = D.ro.lic[t][1]; break; }} }}\n\
               cost = b * Math.max(m + D.ro.extra, D.ro.min) * p + lic + D.ro.cp;\n\
             }}\n\
             put('ci-est-f' + f, eur.format(cost));\n\
           }}\n\
         }}\n\
         var box = document.getElementById('ci-est');\n\
         box.addEventListener('input', run);\n\
         document.addEventListener('azlin:i18n', run);\n\
         run();\n\
         }})();\n",
        data = data_json()
    )
}

/// Puts the section under the top band of the page of CI and links the stylesheet that has its rules.
pub fn insert(html: &str, css_link: &str) -> Result<String, String> {
    let hero = html.find("<section class=\"hero\"").ok_or("the page of CI has no top band")?;
    let end = hero + html[hero..].find("</section>\n").ok_or("the top band of the page of CI has no end")? + "</section>\n".len();
    let head_end = html.find("</head>").ok_or("the page of CI has no head")?;
    let mut out = String::with_capacity(html.len() + 8000);
    out.push_str(&html[..head_end]);
    if !html[..head_end].contains(css_link) {
        out.push_str(css_link);
        out.push('\n');
    }
    out.push_str(&html[head_end..end]);
    out.push_str(&section_html());
    out.push_str(&html[end..]);
    Ok(out)
}

#[cfg(test)]
#[path = "ci_prices_test.rs"]
mod ci_prices_test;
