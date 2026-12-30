//! Turso's Platform API for the control plane's set of databases (ARCH29 9.12.3, 9.12.6; X-DELTA-FACTS1-2): make a database, mint a token of it, invalidate its
//! tokens, delete it, and the one probe the fact-check asked for: does invalidating the tokens of ONE database end the tokens of a second database in the SAME
//! group (`GROUP-REVOKE`)? The calls are the Platform API's as its reference documents them (`POST /v1/organizations/{org}/databases`, `.../auth/tokens`,
//! `.../auth/rotate`, `DELETE .../databases/{name}`); the answers are read tolerantly (a field in either case), and the owner's check on the real service is
//! the evidence that they match. Everything goes through [`Wire`], so the tests run it against a model of the service and nothing here touches the network.

use std::future::Future;
use std::pin::Pin;

use azlin_proto::dbs::{probe, Probe};
use azlin_proto::hrana::HttpPost;
use azlin_proto::units::Days;
use azlin_proto::Secret;

/// Turso's Platform API.
pub const API: &str = "https://api.turso.tech";

/// The prefix of the throw-away databases of the group probe; a leftover of an interrupted run is deleted before the next one starts.
pub const CHECK_PREFIX: &str = "azlin-check-";

/// One request of the Platform API: a method, a URL, the bearer and a body. The answer is the status and the body.
pub trait Wire: Send + Sync {
    fn call<'a>(
        &'a self,
        method: &'static str,
        url: &'a str,
        bearer: &'a str,
        body: Option<Vec<u8>>,
    ) -> Pin<Box<dyn Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>>;
}

impl Wire for reqwest::Client {
    fn call<'a>(
        &'a self,
        method: &'static str,
        url: &'a str,
        bearer: &'a str,
        body: Option<Vec<u8>>,
    ) -> Pin<Box<dyn Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>> {
        Box::pin(async move {
            let method =
                reqwest::Method::from_bytes(method.as_bytes()).map_err(|e| e.to_string())?;
            let mut req = self.request(method, url).bearer_auth(bearer);
            if let Some(body) = body {
                req = req.header("content-type", "application/json").body(body);
            }
            let resp = req.send().await.map_err(|e| e.to_string())?;
            let status = resp.status().as_u16();
            let bytes = azinit::util::http::bytes_capped(resp, 1 << 20)
                .await
                .map_err(|e| e.to_string())?
                .to_vec();
            Ok((status, bytes))
        })
    }
}

/// What a token may do in the one database that it opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum May {
    /// Read every table.
    Read,
    /// Read and write every table.
    Write,
    /// What a server may do table by table where several databases lie at one address: `fleet` is his to write and `ctl` is not.
    AsServer,
}

/// The organization, the group and the Platform API token AzCtl makes databases with: an organization-level token, which no Worker holds (4PD-8).
pub struct Platform {
    pub api_token: Secret<String>,
    pub org: String,
    /// The group the databases are made in (the environment's own).
    pub group: String,
    /// Another base URL than [`API`] (a local stand-in).
    pub base: Option<String>,
}

fn why(status: u16, body: &[u8]) -> String {
    let v: serde_json::Value = serde_json::from_slice(body).unwrap_or_default();
    let said = v["error"]
        .as_str()
        .map(String::from)
        .unwrap_or_else(|| String::from_utf8_lossy(body).chars().take(200).collect());
    format!("Turso Platform API {status}: {said}")
}

fn text_of<'a>(v: &'a serde_json::Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|k| v[*k].as_str())
}

impl Platform {
    fn url(&self, path: &str) -> String {
        let base = self.base.as_deref().unwrap_or(API).trim_end_matches('/');
        format!("{base}/v1/organizations/{}{path}", self.org)
    }

    async fn send<W: Wire>(
        &self,
        w: &W,
        method: &'static str,
        path: &str,
        body: Option<Vec<u8>>,
    ) -> Result<serde_json::Value, String> {
        let url = self.url(path);
        let (status, bytes) = w
            .call(method, &url, self.api_token.expose(), body)
            .await
            .map_err(|e| format!("Turso Platform API: {e}"))?;
        if !(200..300).contains(&status) {
            return Err(why(status, &bytes));
        }
        Ok(serde_json::from_slice(&bytes).unwrap_or_default())
    }

    /// Makes the database `name` in the group: its address (`libsql://<hostname>`).
    ///
    /// # Errors
    /// Turso's refusal, in words.
    pub async fn create_database<W: Wire>(&self, w: &W, name: &str) -> Result<String, String> {
        let body = serde_json::json!({"name": name, "group": self.group})
            .to_string()
            .into_bytes();
        let v = self.send(w, "POST", "/databases", Some(body)).await?;
        let db = &v["database"];
        text_of(db, &["Hostname", "hostname"])
            .map(|h| format!("libsql://{h}"))
            .ok_or_else(|| "Turso Platform API: no hostname in the answer".to_string())
    }

    /// A full-access token of the database `name`, `days` long (a database token, never a group token).
    ///
    /// # Errors
    /// Turso's refusal, in words.
    pub async fn mint_full<W: Wire>(
        &self,
        w: &W,
        name: &str,
        days: azlin_proto::units::Days,
    ) -> Result<String, String> {
        self.mint(w, name, days, May::Write).await
    }

    /// A token of the database `name`, `days` long, with which its holder `may` do no more than that.
    ///
    /// # Errors
    /// Turso's refusal, in words.
    pub async fn mint<W: Wire>(
        &self,
        w: &W,
        name: &str,
        days: azlin_proto::units::Days,
        may: May,
    ) -> Result<String, String> {
        let days = days.get();
        let (rights, body) = match may {
            May::Read => ("&authorization=read-only", b"{}".to_vec()),
            May::Write => ("&authorization=full-access", b"{}".to_vec()),
            May::AsServer => {
                let tables = azlin_token::upkeep::node_permissions();
                ("", tables.to_string().into_bytes())
            }
        };
        let path = format!("/databases/{name}/auth/tokens?expiration={days}d{rights}");
        let v = self.send(w, "POST", &path, Some(body)).await?;
        text_of(&v, &["jwt"])
            .map(String::from)
            .ok_or_else(|| "Turso Platform API: no jwt in the answer".to_string())
    }

    /// The address of the database `name`, and none when there is no such database.
    ///
    /// # Errors
    /// Turso's refusal, in words.
    pub async fn address<W: Wire>(&self, w: &W, name: &str) -> Result<Option<String>, String> {
        if !self.databases(w).await?.iter().any(|there| there == name) {
            return Ok(None);
        }
        let v = self
            .send(w, "GET", &format!("/databases/{name}"), None)
            .await?;
        text_of(&v["database"], &["Hostname", "hostname"])
            .map(|host| Some(format!("libsql://{host}")))
            .ok_or_else(|| "Turso Platform API: no hostname in the answer".to_string())
    }

    /// Invalidates the tokens of the database `name` (Turso rotates its signing key): every token there is, whoever has it.
    ///
    /// # Errors
    /// Turso's refusal, in words.
    pub async fn invalidate<W: Wire>(&self, w: &W, name: &str) -> Result<(), String> {
        self.send(w, "POST", &format!("/databases/{name}/auth/rotate"), None)
            .await
            .map(|_| ())
    }

    /// Deletes the database `name`.
    ///
    /// # Errors
    /// Turso's refusal, in words.
    pub async fn delete_database<W: Wire>(&self, w: &W, name: &str) -> Result<(), String> {
        match self
            .send(w, "DELETE", &format!("/databases/{name}"), None)
            .await
        {
            Ok(_) => Ok(()),
            // already gone is as good as deleted
            Err(e) if e.contains("API 404") => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// The names of the organization's databases.
    ///
    /// # Errors
    /// Turso's refusal, in words.
    pub async fn databases<W: Wire>(&self, w: &W) -> Result<Vec<String>, String> {
        let v = self.send(w, "GET", "/databases", None).await?;
        let listed = v["databases"]
            .as_array()
            .ok_or("Turso Platform API: no list of databases in the answer")?;
        Ok(listed
            .iter()
            .filter_map(|d| text_of(d, &["Name", "name"]).map(String::from))
            .collect())
    }
}

/// What the probe of 9.12.3 (X-DELTA-FACTS1-2) found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GroupRevoke {
    /// The second database's token stopped when the first database's were invalidated: revoking one database's tokens reaches its group.
    Yes,
    /// The second database's token still opens it: revoking is per database.
    No,
    /// Not tried, and why (a stand-in has no group; no right to make databases; a failed positive control).
    NotTried(String),
}

impl GroupRevoke {
    /// The line the check prints after its verdict: information, never a STOP.
    #[must_use]
    pub fn line(&self) -> String {
        match self {
            GroupRevoke::Yes => "GROUP-REVOKE: yes".to_string(),
            GroupRevoke::No => "GROUP-REVOKE: no".to_string(),
            GroupRevoke::NotTried(why) => format!("GROUP-REVOKE: not tried ({why})"),
        }
    }
}

/// The probe: two throw-away databases `azlin-check-<suffix>-a` and `-b` in the group; a token of each, each required to open its own; the tokens of `a`
/// invalidated; one `select 1` with the token of `b`; both databases deleted again, whatever happened (a leftover `azlin-check-*` of an interrupted run is deleted
/// first). `Yes` means one database's revoke reaches the group; the design's answer follows from it (a group per database, or rotation by expiry alone).
pub async fn group_revoke<W: Wire, H: HttpPost + Clone>(
    p: &Platform,
    w: &W,
    http: &H,
    suffix: &str,
) -> GroupRevoke {
    // an interrupted run's leftovers first: a name that is ours by its prefix only
    if let Ok(names) = p.databases(w).await {
        for name in names.iter().filter(|n| n.starts_with(CHECK_PREFIX)) {
            let _ = p.delete_database(w, name).await;
        }
    }
    let (a, b) = (
        format!("{CHECK_PREFIX}{suffix}-a"),
        format!("{CHECK_PREFIX}{suffix}-b"),
    );
    let result = tried(p, w, http, &a, &b).await;
    // always: a failure and a refusal leave nothing behind
    let (da, db) = (
        p.delete_database(w, &a).await,
        p.delete_database(w, &b).await,
    );
    match (result, da.err().or(db.err())) {
        (GroupRevoke::NotTried(why), Some(left)) => GroupRevoke::NotTried(format!(
            "{why}; the throw-away databases may be left: {left}"
        )),
        (result, _) => result,
    }
}

async fn tried<W: Wire, H: HttpPost + Clone>(
    p: &Platform,
    w: &W,
    http: &H,
    a: &str,
    b: &str,
) -> GroupRevoke {
    let not = |why: String| GroupRevoke::NotTried(why);
    let url_a = match p.create_database(w, a).await {
        Ok(u) => u,
        Err(e) => return not(format!("no right to make a database: {e}")),
    };
    let url_b = match p.create_database(w, b).await {
        Ok(u) => u,
        Err(e) => return not(format!("the second database could not be made: {e}")),
    };
    let (tok_a, tok_b) = match (
        p.mint_full(w, a, Days::new(1)).await,
        p.mint_full(w, b, Days::new(1)).await,
    ) {
        (Ok(x), Ok(y)) => (x, y),
        (Err(e), _) | (_, Err(e)) => return not(format!("no token could be minted: {e}")),
    };
    // the positive control: each opens its own, so a refusal later is a revoke and not a typo
    for (url, tok, which) in [(&url_a, &tok_a, a), (&url_b, &tok_b, b)] {
        let found = probe(http.clone(), url, tok).await;
        if found != Probe::Opens {
            return not(format!(
                "{which}'s own token did not open it ({found:?}): the control failed"
            ));
        }
    }
    if let Err(e) = p.invalidate(w, a).await {
        return not(format!("the tokens of {a} could not be invalidated: {e}"));
    }
    match probe(http.clone(), &url_b, &tok_b).await {
        Probe::Opens => GroupRevoke::No,
        Probe::Refused(_) => GroupRevoke::Yes,
        Probe::Unreachable(why) => not(format!(
            "{b} could not be reached after the invalidation: {why}"
        )),
    }
}

#[cfg(test)]
#[path = "turso_tests.rs"]
pub(crate) mod tests;
