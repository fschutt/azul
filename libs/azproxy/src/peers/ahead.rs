//! For which requests something is asked ahead ([`crate::answers::ahead`]): the ones of a person who is signed in to a WordPress, on the server that
//! runs its app.

use azrun::http::Request;

use super::hub::Hub;
use crate::answers::{
    ahead::{Ahead, Running},
    key_of, Key,
};

/// The cookie that says who is signed in. What it holds is checked by the app; here it only tells one person from another.
static SIGNED_IN: &str = "wordpress_logged_in_";
/// Names of a query that are another one each time.
static EACH_TIME: [&str; 4] = ["_wpnonce", "nonce", "_", "_ajax_nonce"];

/// Who is signed in, as a digest.
fn person(request: &Request) -> Option<Key> {
    let cookies = request.headers.iter().filter(|(name, _)| name.eq_ignore_ascii_case("cookie")).flat_map(|(_, value)| value.split(';')).map(str::trim);
    let own: Vec<&[u8]> = cookies.filter(|cookie| cookie.starts_with(SIGNED_IN)).map(str::as_bytes).collect();
    (!own.is_empty()).then(|| key_of(own.into_iter()))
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
    /// Begins to ask ahead for a request to `app`; the app gets the name of it. `None` for a request of nobody, while the database is away, and when the
    /// site says no (`ask_ahead` in its `azproxy.json`).
    #[must_use]
    pub fn ask_ahead(&self, app: &str, request: &Request) -> Option<Running> {
        let who = person(request)?;
        let site = self.sites()?.get(app)?;
        if site.get().and_then(|live| live.meta.as_ref()?.run.as_ref().map(|run| run.ask_ahead)) == Some(false) {
            return None;
        }
        let answers = self.answers_of(app).into_iter().next().filter(|answers| !answers.is_down())?;
        let id = crate::random::hex_token(&mut azul_crypto::rng::OsRng, 10).ok()?;
        let (page, path) = page(request);
        Ahead::begin(&answers, id, who, page, path, !matches!(request.method.as_str(), "GET" | "HEAD"))
    }
}

#[cfg(test)]
#[path = "ahead_test.rs"]
mod tests;
