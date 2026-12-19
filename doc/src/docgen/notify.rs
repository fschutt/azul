//! The "Get notified" form: the markup, the texts and the files it needs.
//!
//! One function renders the form for its three places. These are the popover of the beta banner,
//! the end of a blog post and the form page `/notify.html`. The behavior is in `templates/notify.js`.
//! The script carries no text. Every text is below, so the form has one list of words.
//!
//! `doc/notify.toml` holds the settings. These are the address of the Worker, the version of the
//! consent text and the page that explains what happens to an address.

use std::path::Path;

use serde_derive::Deserialize;

use super::site_map::SiteMap;
use super::{azlin_page, AzlinPage};
use crate::docgen::example_block::esc;
use crate::docgen::docs_chrome::{self, Frame};

/// The settings, compiled into the binary.
static EMBEDDED: &str = include_str!("../../notify.toml");

/// The name of the button that opens the form. The nav agent writes it into the banner.
pub const BUTTON: &str = "Get notified";
/// The heading of the page `/notify.html` and the one line under it.
pub const PAGE_TITLE: &str = "Get product news";
pub const PAGE_LINE: &str = "Pick a product and we email you its news.";
/// The heading of the form of one product: "Get news about" and the name of the product.
pub const NEWS_ABOUT: &str = "Get news about";
pub const EMAIL_LABEL: &str = "Email address";
pub const SUBMIT: &str = "Notify me";
pub const PRODUCT_LABEL: &str = "Product";
pub const SENT: &str = "Thanks. You are on the list.";
pub const INVALID: &str = "Enter a valid email address.";
pub const FAILED: &str = "Could not save your address. Please try again later.";
/// The privacy line of a product form.
pub const PRIVACY_PRODUCT: &str = "We use your address only to send you news about this product.";
/// The privacy line of the form under a blog post.
pub const PRIVACY_BLOG: &str = "We use your address only to tell you about new posts.";
pub const PRIVACY_LINK: &str = "Privacy policy";
/// The label of the field that only a robot fills. It is hidden from everyone else.
const TRAP_LABEL: &str = "Website";

/// The longest address a form takes. RFC 5321 allows 254 characters. The script of the page and
/// the worker hold the same number. A test reads all three.
pub const EMAIL_MAX: usize = 254;

/// Every version of the consent text, oldest first: the version, the product line and the blog line.
/// The Worker stores the version of the line a visitor saw. Add a row when a line changes and raise
/// `consent_version` in `doc/notify.toml`. A test holds the last row against the lines above.
pub static CONSENT_HISTORY: &[(&str, &str, &str)] = &[
    (
        "1",
        "We use your address only to tell you when this product ships.",
        "We use your address only to tell you about new posts.",
    ),
    (
        "2",
        "We use your address only to send you news about this product.",
        "We use your address only to tell you about new posts.",
    ),
];

/// The settings of `doc/notify.toml`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// The origin of the Worker, or empty while it is not set up.
    pub worker_url: String,
    /// The version of the consent text the form shows.
    pub consent_version: String,
    /// A site path of the privacy page, or empty.
    pub privacy_href: String,
}

impl Config {
    /// The settings compiled into the binary (in live mode, the file of the
    /// checkout). A test keeps them valid.
    pub fn embedded() -> Config {
        Config::parse(&crate::live_templates::data("notify.toml", EMBEDDED))
            .unwrap_or_else(|problem| panic!("doc/notify.toml: {problem}"))
    }

    /// Reads and checks the settings.
    pub fn parse(text: &str) -> Result<Config, String> {
        let config: Config = toml::from_str(text).map_err(|e| format!("not readable: {e}"))?;
        config.validate()?;
        Ok(config)
    }

    fn validate(&self) -> Result<(), String> {
        let url = &self.worker_url;
        if !url.is_empty() {
            let (secure, origin) = match (url.strip_prefix("https://"), url.strip_prefix("http://")) {
                (Some(origin), _) => (true, origin),
                (None, Some(origin)) => (false, origin),
                (None, None) => return Err(format!("worker_url must be an https address: {url:?}")),
            };
            if !is_origin_host(origin) {
                return Err(format!("worker_url must be an origin without a path: {url:?}"));
            }
            // plain http is for a Worker that runs on this machine
            let host = origin.split(':').next().unwrap_or("");
            if !secure && host != "127.0.0.1" && host != "localhost" {
                return Err(format!("worker_url must be an https address: {url:?}"));
            }
        }
        let version = &self.consent_version;
        if version.is_empty()
            || version.len() > 32
            || !version
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        {
            return Err(format!("consent_version is not a version: {version:?}"));
        }
        let href = &self.privacy_href;
        if !href.is_empty() && (!href.starts_with('/') || href.starts_with("//")) {
            return Err(format!("privacy_href must be a site path: {href:?}"));
        }
        Ok(())
    }

    /// The address the form posts to, or empty while the Worker is not set up.
    pub fn endpoint(&self) -> String {
        if self.worker_url.is_empty() {
            String::new()
        } else {
            format!("{}/subscribe", self.worker_url)
        }
    }
}

/// True for `host` or `host:port` with a plain host name.
fn is_origin_host(origin: &str) -> bool {
    let (host, port) = match origin.split_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (origin, None),
    };
    let host_ok = !host.is_empty()
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'));
    let port_ok = port.is_none_or(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()));
    host_ok && port_ok
}

/// Where a form sits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement<'a> {
    /// The popover of the banner. The script sets the product of the button that opened it.
    Popover,
    /// The end of a blog post, for this product (`"blog"` for the posts themselves).
    Inline(&'a str),
    /// The page `/notify.html`, which lets the visitor pick a product.
    Page,
}

/// True when `slug` names a product of the site map, or the blog.
pub fn is_known_product(map: &SiteMap, slug: &str) -> bool {
    slug == "blog" || map.products.iter().any(|p| p.id == slug)
}

/// The products the form page lists: the ones that are not hidden.
fn listed_products(map: &SiteMap) -> impl Iterator<Item = &super::site_map::Product> {
    map.products.iter().filter(|p| p.is_public())
}

/// The form for one placement.
pub fn form_html(placement: Placement, config: &Config, map: &SiteMap) -> String {
    let id = match placement {
        Placement::Popover => "notify-pop-form",
        Placement::Inline(_) => "notify-inline-form",
        Placement::Page => "notify-page-form",
    };
    let product_field = match placement {
        Placement::Popover => "<input type=\"hidden\" name=\"product\" value=\"\">".to_string(),
        Placement::Inline(product) => {
            format!("<input type=\"hidden\" name=\"product\" value=\"{}\">", esc(product))
        }
        Placement::Page => {
            let options: String = listed_products(map)
                .map(|p| format!("<option value=\"{}\">{}</option>", esc(&p.id), esc(&p.name)))
                .collect();
            format!(
                "<label for=\"{id}-product\">{PRODUCT_LABEL}</label>\n\
                 <select id=\"{id}-product\" name=\"product\" required>{options}</select>"
            )
        }
    };
    let privacy = match placement {
        Placement::Inline("blog") => PRIVACY_BLOG,
        _ => PRIVACY_PRODUCT,
    };
    let privacy_link = if config.privacy_href.is_empty() {
        String::new()
    } else {
        format!(
            " <a href=\"{}\">{PRIVACY_LINK}</a>",
            esc(&config.privacy_href)
        )
    };
    let endpoint = esc(&config.endpoint());
    let action = if endpoint.is_empty() {
        String::new()
    } else {
        format!(" action=\"{endpoint}\"")
    };
    let consent = esc(&config.consent_version);
    format!(
        "<form class=\"fl-notify-form\" id=\"{id}\" method=\"post\"{action} data-endpoint=\"{endpoint}\" \
         data-msg-sent=\"{SENT}\" data-msg-invalid=\"{INVALID}\" data-msg-failed=\"{FAILED}\">\n\
         {product_field}\n\
         <label for=\"{id}-email\">{EMAIL_LABEL}</label>\n\
         <div class=\"fl-notify-row\">\n\
         <input id=\"{id}-email\" type=\"email\" name=\"email\" autocomplete=\"email\" inputmode=\"email\" \
         autocapitalize=\"off\" spellcheck=\"false\" maxlength=\"{EMAIL_MAX}\" required aria-describedby=\"{id}-status\">\n\
         <button class=\"btn btn-primary\" type=\"submit\">{SUBMIT}</button>\n\
         </div>\n\
         <input type=\"hidden\" name=\"consent\" value=\"{consent}\">\n\
         <div class=\"fl-notify-hp\" aria-hidden=\"true\"><label>{TRAP_LABEL}\
         <input type=\"text\" name=\"website\" tabindex=\"-1\" autocomplete=\"off\"></label></div>\n\
         <p class=\"fl-notify-status\" id=\"{id}-status\" role=\"status\" aria-live=\"polite\"></p>\n\
         <p class=\"fl-notify-privacy\">{privacy}{privacy_link}</p>\n\
         </form>"
    )
}

/// The stylesheet and the script of the form, for a `<head>`.
pub fn asset_tags() -> &'static str {
    "<link rel=\"stylesheet\" href=\"/notify.css\">\n<script src=\"/notify.js\" defer></script>"
}

/// The popover that the buttons with `data-notify` open. It stays hidden until `notify.js` opens it.
/// The banner brings the styles and the script. Without the script its link leads to the form page.
pub fn popover_html(config: &Config, map: &SiteMap) -> String {
    format!(
        "<div class=\"fl-notify-pop\" id=\"notify-pop\" popover=\"manual\" role=\"dialog\" \
         aria-label=\"{BUTTON}\" data-i18n-en data-pagefind-ignore hidden>\n{form}\n</div>",
        form = form_html(Placement::Popover, config, map)
    )
}

/// The popover for a page that has a beta banner, given the banner's HTML. A page without a banner
/// has no button to open it and gets nothing. The navigation calls this once per page.
pub fn banner_popover(banner_html: &str) -> String {
    if banner_html.trim().is_empty() {
        return String::new();
    }
    popover_html(&Config::embedded(), &SiteMap::embedded())
}

/// The form at the end of a blog post.
pub fn inline_section(product: &str, config: &Config, map: &SiteMap) -> String {
    // the form of a product names the product; the form of the blog keeps the name of the button
    let title = match map.products.iter().find(|p| p.id == product) {
        Some(p) => format!("{NEWS_ABOUT} {}", esc(&p.name)),
        None => BUTTON.to_string(),
    };
    format!(
        "<section class=\"fl-notify-inline\" aria-labelledby=\"notify-inline-title\" data-pagefind-ignore>\n\
         <h2 id=\"notify-inline-title\">{title}</h2>\n{form}\n</section>",
        form = form_html(Placement::Inline(product), config, map)
    )
}

/// The page `/notify.html`: the form without a script, for the visitors the popover does not reach.
/// The Worker sends a plain form back here with `#sent` or `#failed`.
pub fn page_html(config: &Config, map: &SiteMap) -> String {
    let inner = format!(
        "<div class=\"docs-content\">\n\
         <div class=\"fl-notify-result\" id=\"sent\" role=\"status\">{SENT}</div>\n\
         <div class=\"fl-notify-result fl-notify-failed\" id=\"failed\" role=\"status\">{FAILED}</div>\n\
         <p>{PAGE_LINE}</p>\n\
         <div class=\"fl-notify-inline\">\n{form}\n</div>\n\
         </div>\n",
        form = form_html(Placement::Page, config, map)
    );
    let main_html = docs_chrome::sections(PAGE_TITLE, &Frame::default(), &inner);
    azlin_page(
        &AzlinPage {
            title: format!("{PAGE_TITLE} - Azlin"),
            active_nav: "",
            head_extra: format!("<meta name=\"robots\" content=\"noindex\">\n{}", asset_tags()),
            page_css: None,
            main_html,
        },
        true,
    )
}

/// Writes `notify.css`, `notify.js` and the form page into the root of the deployed site.
pub fn write_site_files(root: &Path) -> anyhow::Result<()> {
    let config = Config::embedded();
    if config.worker_url.is_empty() {
        eprintln!(
            "warning: doc/notify.toml has no worker_url. The form shows an error when a visitor \
             sends it. Run scripts/notify_setup.sh and commit doc/notify.toml."
        );
    }
    let css = crate::live_templates::template!("notify.css");
    let js = crate::live_templates::template!("notify.js");
    std::fs::write(root.join("notify.css"), css.as_bytes())?;
    std::fs::write(root.join("notify.js"), js.as_bytes())?;
    let page = page_html(&config, &SiteMap::embedded());
    super::write_page_clean_url(root, "notify", &page)
}

#[cfg(test)]
#[path = "notify_test.rs"]
mod notify_test;
