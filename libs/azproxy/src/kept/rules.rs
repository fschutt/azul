//! Which pages of a version are kept and when they are made again: `pages` of `azproxy.json`, or `[app_cache]` of an older package. Read once
//! for a version ([`Rules::of`]).
//!
//! A query makes a page of its own only when somebody says so: the publisher, or the site itself by a link on one of its pages
//! (`/product.php?id=5` on the front page says that `id` makes pages of `/product.php`, see [`Names::Linked`]). Everything else a visitor puts
//! behind the `?` goes to the app and is not kept, so nobody fills the memory with pages that he made up names for.

use azlin_sdt::{
    pattern::Pattern,
    sitemeta::SiteMeta,
    sitemeta_run::{glob_matches, AppCache},
};

use super::ask::name_of;

/// When a page is made again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Again {
    /// Every so many seconds.
    Every(u64),
    /// Once for each version.
    Deploy,
    /// The page is never kept.
    Never,
}

/// What the rules say for one path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plan {
    pub again: Again,
    /// Whether the page is made again when a table it reads was written.
    pub on_write: bool,
}

/// The names of a query that make a page of their own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Names {
    /// Every name but the ones of `bypass_names` (`[app_cache]`).
    Any,
    /// The names that links on the pages of the site have for the same path.
    Linked,
}

/// Where the plan of a path comes from.
#[derive(Clone, Debug)]
enum Plans {
    /// One for every path (`[app_cache]`).
    One(Plan),
    /// The rows of a test, until the ones of `azproxy.json` are on master; the first one that matches counts.
    #[cfg(test)]
    Rows(Vec<(Pattern, Plan)>, Plan),
}

/// The names that advertising adds to the address of a page and that no page reads.
pub static ADVERTISING: [&str; 14] = ["utm_*", "fbclid", "gclid", "gbraid", "wbraid", "msclkid", "dclid", "yclid", "twclid", "ttclid", "li_fat_id", "mc_cid", "mc_eid", "_ga"];
/// The names that never make a page, whoever links to them: a search, a preview, something that is done by asking.
pub static NEVER_A_PAGE: [&str; 22] = [
    "s", "q", "query", "search", "preview*", "*nonce", "*token", "action", "do", "add-to-cart", "remove_item", "replytocom", "customize_*", "code", "state", "key", "sid", "PHPSESSID", "session*", "redirect*", "return*", "azp-*",
];
/// The cookies of counting scripts and of this program: no page is another one because of them, whatever else a site allows. A visitor with any other
/// cookie may be logged in, and is answered by the app. WooCommerce gives `sbjs_*` and `tk_*` to everybody who opens a second page, and Stripe its own
/// two; without them here no visitor of a shop would get a kept page.
pub static HARMLESS_COOKIES: [&str; 27] = [
    "azp-bucket", "_ga*", "_gid", "_gat*", "_fbp", "_fbc", "_gcl_*", "_pk_*", "_hj*", "_uet*", "_clck", "_clsk", "sbjs_*", "tk_ai", "tk_or", "tk_lr", "tk_r3d", "tk_tc", "__stripe_mid", "__stripe_sid", "__utm*",
    "__hstc", "__hssc", "__hssrc", "hubspotutk", "_ttp", "_pin_unauth",
];
/// The cookies that may make another page and say nothing of who somebody is: a cart, a language, what he answered to the question about cookies, the
/// name in the form of a comment. The app makes the page of such a visitor, with the answers of the database that are kept for everybody.
pub static NOBODYS_COOKIES: [&str; 18] = [
    "woocommerce_*", "wp_woocommerce_session_*", "pll_language", "wp-wpml_*", "comment_author_*", "wordpress_test_cookie", "cookie_notice_accepted", "hu-consent", "cmplz_*", "cookieyes-consent", "cookielawinfo-*",
    "viewed_cookie_policy", "CookieConsent", "OptanonConsent", "OptanonAlertBoxClosed", "borlabs-cookie", "real_cookie_banner*", "moove_gdpr_popup",
];

/// Whether a list of names, prefixes `name*` and suffixes `*name` has this one.
pub fn has_name<'a>(mut list: impl Iterator<Item = &'a str>, name: &str) -> bool {
    list.any(|allowed| azlin_sdt::sitemeta_run::glob_matches(allowed, name))
}

/// Whether no page is another one because of this cookie; `allowed`: what the site says.
#[must_use]
pub fn is_harmless(name: &str, allowed: &[String]) -> bool {
    has_name(HARMLESS_COOKIES.into_iter().chain(allowed.iter().map(String::as_str)), name)
}

/// What a version says about its kept pages.
#[derive(Clone, Debug)]
pub struct Rules {
    plans: Plans,
    pub names: Names,
    /// Paths that are never kept, whatever the plans say.
    pub bypass: Vec<Pattern>,
    /// Names of a query whose request goes to the app.
    pub bypass_names: Vec<String>,
    /// Names of a query that change nothing.
    pub ignored: Vec<String>,
    /// The cookies that change no page, besides [`HARMLESS_COOKIES`].
    pub cookies: Vec<String>,
    /// How long after its time an old copy may be given; `None` for the rule of [`Rules::given_for`].
    pub stale: Option<u64>,
    /// The pages that the publisher names one by one, with their query, in his order.
    pub listed: Vec<String>,
    /// The most pages that a deploy picks and renders besides them; 0 when it picks none.
    pub pick: usize,
    pub most_entry: usize,
    pub most_bytes: usize,
    /// The most pages of one path (with other queries) and the most classes of one page.
    pub most_variants: usize,
}

/// The size limits of a version that names none.
const MOST_ENTRY: usize = 4 * 1024 * 1024;
const MOST_BYTES: usize = 128 * 1024 * 1024;
const MOST_VARIANTS: usize = 256;

fn texts(list: &[&str]) -> Vec<String> {
    list.iter().map(|text| (*text).to_string()).collect()
}

impl Rules {
    fn new(plans: Plans, listed: Vec<String>, pick: usize) -> Rules {
        Rules {
            plans,
            names: Names::Linked,
            bypass: Vec::new(),
            bypass_names: texts(&NEVER_A_PAGE),
            ignored: texts(&ADVERTISING),
            cookies: Vec::new(),
            stale: None,
            listed,
            pick,
            most_entry: MOST_ENTRY,
            most_bytes: MOST_BYTES,
            most_variants: MOST_VARIANTS,
        }
    }

    /// Rules of rows, for the tests.
    #[cfg(test)]
    pub(crate) fn rows(rows: &[(&str, Again, bool)], rest: Again, listed: &[&str], pick: usize) -> Rules {
        let rows = rows.iter().map(|(pattern, again, on_write)| (Pattern::parse(pattern).unwrap(), Plan { again: *again, on_write: *on_write })).collect();
        Rules::new(Plans::Rows(rows, Plan { again: rest, on_write: true }), texts(listed), pick)
    }

    /// The rules of an older package.
    #[must_use]
    pub fn of_app_cache(cache: &AppCache) -> Rules {
        let size = |bytes: u64| usize::try_from(bytes).unwrap_or(usize::MAX);
        let mut listed: Vec<String> = Vec::new();
        for page in &cache.warm {
            if !listed.contains(page) {
                listed.push(page.clone());
            }
        }
        Rules {
            names: Names::Any,
            bypass: cache.bypass.iter().filter_map(|text| Pattern::parse(text).ok()).collect(),
            // What is done by asking is never a page, also where the package does not say so: a visitor who puts something into a cart would wait
            // for a render that nobody can keep, and then ask the app himself.
            bypass_names: cache.bypass_query.iter().cloned().chain(texts(&NEVER_A_PAGE)).collect(),
            ignored: cache.ignore_query.clone(),
            cookies: cache.allow_cookies.clone(),
            stale: Some(cache.stale_while_revalidate),
            most_entry: size(cache.max_entry_kb.saturating_mul(1024)),
            most_bytes: size(cache.max_mb.saturating_mul(1024 * 1024)),
            most_variants: size(cache.max_variants_per_path).max(1),
            ..Rules::new(Plans::One(Plan { again: Again::Every(cache.ttl.max(1)), on_write: true }), listed, 0)
        }
    }

    /// The rules of a version; `None` for one that keeps no page.
    #[must_use]
    pub fn of(meta: &SiteMeta) -> Option<Rules> {
        meta.run.as_ref()?;
        meta.app_cache.as_ref().map(Rules::of_app_cache)
    }

    /// What is planned for `path`, whatever its query; `None` for a path that is never kept.
    #[must_use]
    pub fn plan(&self, path: &str) -> Option<Plan> {
        if self.bypass.iter().any(|pattern| pattern.matches(path).is_some()) {
            return None;
        }
        let plan = match &self.plans {
            Plans::One(plan) => *plan,
            #[cfg(test)]
            Plans::Rows(rows, rest) => rows.iter().find(|(pattern, _)| pattern.matches(path).is_some()).map_or(*rest, |(_, plan)| *plan),
        };
        (plan.again != Again::Never).then_some(plan)
    }

    /// The plan for a page, whose query is as [`super::ask::address`] writes it; `None` for one that is never kept. `linked` says whether a
    /// page of the site links to this path with a name.
    #[must_use]
    pub fn keeps(&self, path: &str, query: &str, linked: &dyn Fn(&str) -> bool) -> Option<Plan> {
        let plan = self.plan(path)?;
        if query.is_empty() || self.listed.iter().any(|page| page.split_once('?').is_some_and(|(of, with)| of == path && with == query)) {
            return Some(plan);
        }
        let mut before = None;
        // The parts are in order, so a name that is written twice is written twice in a row.
        let fine = query.split('&').all(|pair| {
            let name = name_of(pair);
            let twice = before.replace(name) == Some(name);
            self.may_make_a_page(name) && match self.names {
                Names::Any => true,
                Names::Linked => !twice && linked(name),
            }
        });
        fine.then_some(plan)
    }

    /// Whether a name of a query may make a page at all.
    #[must_use]
    pub fn may_make_a_page(&self, name: &str) -> bool {
        !name.is_empty() && !self.bypass_names.iter().any(|pattern| glob_matches(pattern, name))
    }

    /// How long a copy is given after its time, while a new one is made or cannot be made. A page that nobody asked for in eight times its
    /// time, or in a day, is made for the next visitor and not given as it was then.
    #[must_use]
    pub fn given_for(&self, again: Again) -> u64 {
        match again {
            Again::Every(seconds) => self.stale.unwrap_or_else(|| seconds.saturating_mul(8).max(86_400)),
            Again::Deploy | Again::Never => u64::MAX,
        }
    }
}

#[cfg(test)]
#[path = "rules_test.rs"]
mod tests;
