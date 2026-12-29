//! Which pages of a version are kept and when they are made again: `pages` of `azproxy.json`, or `[app_cache]` of an older package. Read once
//! for a version ([`Rules::of`]).
//!
//! A query makes a page of its own only when somebody says so ([`Says`]): the publisher, the site itself by a link on one of its pages
//! (`/product.php?id=5` on the front page says that `id` makes pages of `/product.php`, see [`super::Kept::learn_links`]), or several different visitors
//! who ask for the same address ([`super::crowd`]). They speak for this one address and not for its names. A link that crawlers are told to leave alone
//! (`rel="nofollow"`: into the cart, onto a wish list) says that the names in it do something, and no visitors make a page of one of them. Everything
//! else a visitor puts behind the `?` goes to the app with his cookies and is not kept. So nobody fills the memory with pages that he made up, and an
//! address that does something is asked for once, by the visitor, and not before that for everybody. An address is judged as the app reads it: with
//! `%73` for `s` it is a search as well ([`as_read`]).
//!
//! No name of an app stands here: what only one app needs says its template (`bypass`, `bypass_query` and `allow_cookies` in `app_cache`).

use std::borrow::Cow;

use azlin_sdt::{
    pattern::Pattern,
    sitemeta::SiteMeta,
    sitemeta_run::{glob_matches, AppCache},
};
use azrun::http::percent_decode;

use super::{ask::name_of, pick, why::Why};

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

/// Who says that an address is a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Says {
    /// The publisher, or the choice of the deploy.
    Owner,
    /// The site: a page of it links to the address, or it has no query.
    Site,
    /// Several visitors who asked for it.
    Visitors,
}

impl Says {
    /// The word in the file of a page.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Says::Owner => "owner",
            Says::Site => "site",
            Says::Visitors => "visitors",
        }
    }

    #[must_use]
    pub fn of_word(word: &str) -> Option<Says> {
        [Says::Owner, Says::Site, Says::Visitors].into_iter().find(|says| says.word() == word)
    }
}

/// What the memory knows of the query of an address.
pub struct Known<'a> {
    /// Whether a page of the site links to this path with a name.
    pub linked: &'a dyn Fn(&str) -> bool,
    /// Whether the site has links with a name that crawlers are told to leave alone.
    pub left_alone: &'a dyn Fn(&str) -> bool,
    /// Whether several visitors asked for the whole address.
    pub shared: bool,
    /// Whether a page or the sitemap of the site names the path, for one that does not look like a page ([`pick::looks`]).
    pub named: bool,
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
pub static NEVER_A_PAGE: [&str; 18] =
    ["s", "q", "query", "search", "preview*", "*nonce", "*token", "action", "do", "code", "state", "key", "sid", "PHPSESSID", "session*", "redirect*", "return*", "azp-*"];
/// The cookies of this program and of the counting scripts that any site may load: no page is another one because of them, whatever else a site allows.
/// A visitor with any other cookie may be logged in, and is answered by the app. The scripts that one app brings along have their cookies in
/// `allow_cookies` of its template.
pub static HARMLESS_COOKIES: [&str; 24] = [
    "azp-at", "azp-bucket", "azp-clean", "sbjs_*", "_ga*", "_gid", "_gat*", "_fbp", "_fbc", "_gcl_*", "_pk_*", "_hj*", "_uet*", "_clck", "_clsk", "__utm*", "__hstc", "__hssc", "__hssrc", "hubspotutk", "_ttp", "_pin_unauth", "__stripe_mid",
    "__stripe_sid",
];

/// Whether a list of names, prefixes `name*` and suffixes `*name` has this one.
pub fn has_name<'a>(mut list: impl Iterator<Item = &'a str>, name: &str) -> bool {
    list.any(|allowed| azlin_sdt::sitemeta_run::glob_matches(allowed, name))
}

/// A path or a name with its `%73` as letters; `None` when that is no text.
fn as_read(text: &str) -> Option<Cow<'_, str>> {
    if text.contains('%') { percent_decode(text).map(Cow::Owned) } else { Some(Cow::Borrowed(text)) }
}

/// The name of a query as an app gets it. PHP takes `wish[0]` for a part of `wish`, writes `_` for a point, a space and an open bracket alone, and leaves
/// spaces at the front out: whatever language the app has, a name that may be a forbidden one is taken for it.
pub(super) fn name_as_read(name: &str) -> Option<String> {
    let name = name_in_letters(name)?;
    let whole = name.split_once('[').filter(|(_, rest)| rest.contains(']')).map_or(name.as_str(), |(whole, _)| whole);
    Some(whole.trim_start().replace(['.', ' ', '['], "_"))
}

/// The same name with nothing cut off: `wish[0]` of `wish%5B0%5D`, for a list that has it like this.
pub(super) fn name_in_letters(name: &str) -> Option<String> {
    Some(as_read(name)?.replace('+', " "))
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
    /// Paths that are never kept, whatever the plans say.
    pub bypass: Vec<Pattern>,
    /// Names of a query whose request goes to the app.
    pub bypass_names: Vec<String>,
    /// Names of a query that change nothing.
    pub ignored: Vec<String>,
    /// The cookies of which the owner says that they change no page, besides [`HARMLESS_COOKIES`]: a visitor who has one gets the kept page, and a page
    /// that sets one is kept without it ([`super::copy::read`]).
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
            bypass: cache.bypass.iter().filter_map(|text| Pattern::parse(text).ok()).collect(),
            // What is done by asking is never a page, also where the package does not say so and a page has a plain link to it.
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
        let read = as_read(path)?;
        if self.bypass.iter().any(|pattern| pattern.matches(path).is_some() || pattern.matches(&read).is_some()) {
            return None;
        }
        let plan = match &self.plans {
            Plans::One(plan) => *plan,
            #[cfg(test)]
            Plans::Rows(rows, rest) => rows.iter().find(|(pattern, _)| pattern.matches(&read).is_some()).map_or(*rest, |(_, plan)| *plan),
        };
        (plan.again != Again::Never).then_some(plan)
    }

    /// The plan for a page, whose query is as [`super::ask::address`] writes it, and who says that it is one.
    ///
    /// # Errors
    ///
    /// Why the address is never kept, or not yet.
    pub fn keeps(&self, path: &str, query: &str, known: &Known<'_>) -> Result<(Plan, Says), Why> {
        let plan = self.plan(path).ok_or(Why::Settings)?;
        if query.is_empty() {
            // The first try for everybody comes without the cookies of the visitor and has the effect of the address all the same: `/like/17` would count
            // twice, and the key of `/newsletter/confirm/KEY` would be used up before the visitor's own request comes.
            let looks = as_read(path).map_or(pick::Looks::Deed, |read| pick::looks(&read)).max(pick::looks(path));
            return match looks {
                pick::Looks::Page => Ok((plan, Says::Site)),
                pick::Looks::OfOne | pick::Looks::Deed if known.named => Ok((plan, Says::Site)),
                pick::Looks::OfOne | pick::Looks::Deed if self.listed.iter().any(|page| page == path) => Ok((plan, Says::Owner)),
                pick::Looks::OfOne | pick::Looks::Deed => Err(Why::NoLook),
            };
        }
        if self.listed.iter().any(|page| page.split_once('?').is_some_and(|(of, with)| of == path && with == query)) {
            return Ok((plan, Says::Owner));
        }
        let (mut before, mut linked, mut alone) = (None, true, None);
        // The parts are in order, so a name that is written twice is written twice in a row.
        for name in query.split('&').map(name_of) {
            if !self.may_make_a_page(name) {
                return Err(Why::query(name));
            }
            if before.replace(name) == Some(name) {
                return Err(Why::twice(name));
            }
            linked &= (known.linked)(name);
            alone = alone.or_else(|| ((known.left_alone)(name) || [name_in_letters(name), name_as_read(name)].iter().flatten().any(|name| (known.left_alone)(name))).then_some(name));
        }
        match (linked, alone) {
            (true, _) => Ok((plan, Says::Site)),
            (false, Some(name)) => Err(Why::left_alone(name)),
            (false, None) if !pick::is_a_page(path) || as_read(path).is_none_or(|read| !pick::is_a_page(&read)) => Err(Why::NoLook),
            (false, None) if known.shared => Ok((plan, Says::Visitors)),
            (false, None) => Err(Why::NobodyLinks),
        }
    }

    /// Whether a name of a query may make a page at all, as it is written and as the app reads it. One that nobody can read makes none.
    #[must_use]
    pub fn may_make_a_page(&self, name: &str) -> bool {
        let (Some(read), Some(letters)) = (name_as_read(name), name_in_letters(name)) else { return false };
        !read.is_empty() && !self.bypass_names.iter().any(|pattern| [name, &letters, &read].into_iter().any(|name| glob_matches(pattern, name)))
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
