//! Whose answers of the database the app gets for a request, on the server that runs it.
//!
//! A person who is signed in to a WordPress may have to see at once what somebody wrote past every server, so nothing that is kept is for him: his
//! questions are asked ahead ([`crate::answers::ahead`]). A visitor with a cart, a language or an answer to the question about cookies gets a page of his
//! own, and what the page asks of the products and the settings is the same as for everybody: he gets the kept answers ([`crate::answers`]), and none of
//! his is kept.

use azrun::http::{percent_decode, Request};

use super::hub::Hub;
use crate::answers::{
    ahead::{Ahead, Running},
    key_of, Key,
};
use crate::{
    kept::rules::{has_name, HARMLESS_COOKIES, NOBODYS_COOKIES},
    relay::front::VISITOR,
};

/// The cookie that says who is signed in. What it holds is checked by the app; here it only tells one person from another.
static SIGNED_IN: &str = "wordpress_logged_in_";
/// What the address of a request of nobody may not have, wherever the WordPress lies: these sign somebody in, run jobs or belong to the ones who work here.
static NOT_FOR_VISITORS: [&str; 5] = ["wp-admin", "wp-login.php", "wp-cron.php", "xmlrpc.php", "wp-json"];
/// Names of a query that are another one each time.
static EACH_TIME: [&str; 4] = ["_wpnonce", "nonce", "_", "_ajax_nonce"];

/// Who is signed in, as a digest.
fn person(request: &Request) -> Option<Key> {
    let cookies = request.headers.iter().filter(|(name, _)| name.eq_ignore_ascii_case("cookie")).flat_map(|(_, value)| value.split(';')).map(str::trim);
    let own: Vec<&[u8]> = cookies.filter(|cookie| cookie.starts_with(SIGNED_IN)).map(str::as_bytes).collect();
    (!own.is_empty()).then(|| key_of(own.into_iter()))
}

/// Whose answers the app gets.
#[must_use]
pub enum Whose {
    /// The ones that are asked for this request alone, ahead of the app.
    Person(Running),
    /// The ones that are kept for everybody.
    Visitor,
    /// Each question is asked when the app asks it.
    Each,
}

impl Whose {
    /// The name of the request at the door of the relay, when it has one.
    #[must_use]
    pub fn name(&self) -> Option<&str> {
        match self {
            Whose::Person(running) => Some(running.id()),
            Whose::Visitor => Some(VISITOR),
            Whose::Each => None,
        }
    }
}

/// Whether a request only looks at something, and nothing in it says who asks.
fn is_of_a_visitor(request: &Request) -> bool {
    if !matches!(request.method.as_str(), "GET" | "HEAD") {
        return false;
    }
    let (path, query) = request.target.split_once('?').unwrap_or((&request.target, ""));
    let Some(path) = percent_decode(path) else { return false };
    if path.split('/').any(|part| NOT_FOR_VISITORS.contains(&part)) {
        return false;
    }
    // The REST interface of a site with plain addresses is a page like the others by its path. PHP reads `rest.route` and `rest%5Froute` as this name too.
    let is_rest = |name: &str| percent_decode(name).is_none_or(|name| name.replace('+', " ").trim_start().replace(['.', ' ', '['], "_").starts_with("rest_route"));
    if query.split('&').any(|part| is_rest(part.split_once('=').map_or(part, |(name, _)| name))) {
        return false;
    }
    request.headers.iter().all(|(name, value)| {
        if name.eq_ignore_ascii_case("cookie") {
            let names = value.split(';').map(|part| part.split_once('=').map_or(part, |(name, _)| name).trim());
            return names.filter(|name| !name.is_empty()).all(|name| has_name(HARMLESS_COOKIES.into_iter().chain(NOBODYS_COOKIES), name));
        }
        !["authorization", "proxy-authorization", "x-wp-nonce"].iter().any(|not| name.eq_ignore_ascii_case(not))
    })
}

/// The page of a request, and its path alone.
fn page(request: &Request) -> (Key, Key) {
    let (path, query) = request.target.split_once('?').unwrap_or((&request.target, ""));
    let method = request.method.as_bytes();
    let parts = query.split('&').filter(|pair| !EACH_TIME.contains(&pair.split('=').next().unwrap_or(""))).map(str::as_bytes);
    // The REST interface of a site with plain addresses has all its paths in the query.
    let route = query.split('&').find(|pair| pair.starts_with("rest_route=")).unwrap_or("");
    (key_of([method, path.as_bytes()].into_iter().chain(parts)), key_of([method, path.as_bytes(), route.trim_end_matches(|c: char| c.is_ascii_digit()).as_bytes()].into_iter()))
}

impl Hub {
    /// Whose answers the app `app` gets for a request, until the value is dropped. Each question is asked while the database is away, and `ask_ahead` in
    /// the `azproxy.json` of the site says whether something is asked ahead.
    pub fn whose(&self, app: &str, request: &Request) -> Whose {
        let who = person(request);
        if who.is_none() && !is_of_a_visitor(request) {
            return Whose::Each;
        }
        let Some(site) = self.sites().and_then(|sites| sites.get(app)) else { return Whose::Each };
        let Some(answers) = self.answers_of(app).into_iter().next().filter(|answers| !answers.is_down()) else { return Whose::Each };
        let Some(who) = who else { return Whose::Visitor };
        if site.get().and_then(|live| live.meta.as_ref()?.run.as_ref().map(|run| run.ask_ahead)) == Some(false) {
            return Whose::Each;
        }
        // Without a name for it, and when too many run, his questions are asked one after the other.
        let Ok(id) = crate::random::hex_token(&mut azul_crypto::rng::OsRng, 10) else { return Whose::Each };
        let (page, path) = page(request);
        Ahead::begin(&answers, id, who, page, path, !matches!(request.method.as_str(), "GET" | "HEAD")).map_or(Whose::Each, Whose::Person)
    }
}

#[cfg(test)]
#[path = "ahead_test.rs"]
mod tests;
