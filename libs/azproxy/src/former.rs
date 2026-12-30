//! What a server has of its sites from the networks that it was in before, as it tells the computer of the owner.
//!
//! A server that was moved goes on showing the copy of a site from its network before, until the site is published in the network of now
//! ([`crate::store::served`]). `azproxy site list` names these copies beside the sites of now, and a deploy asks for them first: when a copy holds files that
//! visitors made, or secrets that azproxy made for the app, the owner says whether the new site takes them over ([`crate::netsite::Start`]).
//!
//! Example: `web1` was in the network `main` with a shop and its uploads, and goes to `side`. `azproxy site list` says that `web1` shows the shop from the
//! network before, and `azproxy deploy shop/ --network side` asks what happens to the uploads before it sends anything.

use serde_json::{json, Value};

use azdrive_cli::tools::exit::Failure;

use crate::{
    peers::secrets,
    relay::store::valid_secret_name,
    sitelist::Listing,
    store::{
        rooms::RoomName,
        served::{self, Copy, Served},
        valid_site_name, Store,
    },
};

/// The most copies that are read of the answer of one server.
const MOST: usize = 1_000;
/// The most characters of a reason that a server gives.
const REASON_MAX: usize = 300;

/// The copy of one site from a network before.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Former {
    pub host: String,
    /// The folder of the network that it is from.
    pub from: RoomName,
    /// Whether visitors get this copy now. False for one whose place the site of now takes in a moment.
    pub answers: bool,
    /// Why visitors get nothing of it although it is the copy that answers: a pause, or a sign-in that this copy does not know.
    pub shut: Option<String>,
    /// Why the site of now does not answer yet.
    pub waits: Option<String>,
    /// Whether its app keeps files that visitors made.
    pub files: bool,
    /// The names of the secrets that azproxy made for its app.
    pub keys: Vec<String>,
    /// Whether its app runs on this server, so that the files lie here.
    pub runs: bool,
    /// Whether the owner has still to say what happens to the files and the secrets.
    pub asks: bool,
    /// Whether its app had a mail server, and the site of now has none yet. No version says whether its app sends mail, so the site does not wait for it.
    pub mail: bool,
    /// Whether its time is over. It is named for what lies here still, and no site uses: its files, or its mail server.
    pub over: bool,
}

/// What the owner said about them.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    FromBefore,
    Empty,
}

impl Answer {
    /// The flag of the command.
    #[must_use]
    pub const fn flag(self) -> &'static str {
        match self {
            Answer::FromBefore => "from-before",
            Answer::Empty => "empty",
        }
    }
}

/// The copies that lie in the folders from before on this server (the one named, when `only` says so): the ones whose time is not over, and the ones that have
/// files which no site took over.
///
/// # Errors
///
/// A folder or a mark that cannot be read: nobody may take that for a server without such copies.
pub fn collect(store: &Store, now: u64, only: Option<&str>) -> Result<Vec<Former>, Failure> {
    let served = Served::look(store)?;
    let mut found = Vec::new();
    for host in served.hosts_of_before().into_keys().filter(|host| only.is_none_or(|only| only == host)) {
        let (old, over) = match served.before(&host)? {
            Some(old) => (old, false),
            None => match served.left(&host)? {
                Some(old) => (old, true),
                None => continue,
            },
        };
        let Some(from) = old.site().room_name() else { continue };
        let waits = if over { None } else { served::waits(store, &host, &old) };
        let keys: Vec<String> = secrets::made(&old.site().proxy(), &host)?.into_iter().map(|secret| secret.name).collect();
        let files = old.keeps_files();
        found.push(Former {
            answers: !over && matches!(served.copy(&host)?, Some(Copy::Before(_))),
            shut: if over { None } else { old.shut(&[], now) },
            asks: !over && (files || !keys.is_empty()) && served::waits_for_the_answer(store, &host, &old)?,
            waits: waits.map(|waits| waits.words(&host)),
            runs: old.has_its_files_here(),
            mail: old.had_mail(),
            over,
            from,
            files,
            keys,
            host,
        });
    }
    Ok(found)
}

impl Former {
    /// Whether the new site can take something over from it.
    #[must_use]
    pub fn has_something(&self) -> bool {
        self.files || !self.keys.is_empty()
    }

    /// What it holds: `files of its visitors, the secret APP_KEY of its app`.
    #[must_use]
    pub fn holds(&self) -> String {
        let mut parts = Vec::new();
        if self.files {
            parts.push(if self.runs { "files of its visitors".to_string() } else { "a folder for files of its visitors, which were on another server of that network".to_string() });
        }
        match self.keys.as_slice() {
            [] => {}
            [one] => parts.push(format!("the secret {one} of its app")),
            many => parts.push(format!("the secrets {} of its app", many.join(", "))),
        }
        if parts.is_empty() { "nothing that a new site could take over".to_string() } else { parts.join(" and ") }
    }

    /// One line about it on the server `name`.
    #[must_use]
    pub fn line(&self, name: &str) -> String {
        let mail = if self.mail { format!("\n    its app had a mail server there, and the site has none in this network: azproxy mail set --site {} --host NAME --from ADDRESS", self.host) } else { String::new() };
        if self.over {
            let holds = if self.runs { format!("{} from the network before are still there, and no site uses them", self.holds()) } else { "the copy from the network before is not used any more".to_string() };
            return format!("  {name}: {}: {holds}. To end that copy: azproxy site remove {} --from-before --proxy {name}{mail}\n", self.host, self.host);
        }
        let shown = match (&self.shut, self.answers) {
            (Some(why), true) => format!("{} is from the network before, and visitors get nothing of it: {why}", self.host),
            (None, true) => format!("visitors of {} get the copy from the network before", self.host),
            (_, false) => format!("the copy of {} from the network before is not shown any more in a moment", self.host),
        };
        let holds = if self.has_something() { format!("; it holds {}", self.holds()) } else { String::new() };
        let waits = self.waits.as_ref().map(|why| format!("\n    {why}")).unwrap_or_default();
        format!("  {name}: {shown}{holds}{waits}{mail}\n")
    }

    pub(crate) fn to_json(&self) -> Value {
        json!({ "host": self.host, "from": self.from.to_string(), "answers": self.answers, "shut": self.shut, "waits": self.waits, "files": self.files, "keys": self.keys, "runs": self.runs, "asks": self.asks, "mail": self.mail, "over": self.over })
    }

    fn from_json(row: &Value) -> Option<Former> {
        let words = |name: &str| match row.get(name) {
            Some(Value::String(text)) => Some(Some(azlin_sdt::asks::written(&text.chars().take(REASON_MAX).collect::<String>()))),
            Some(Value::Null) => Some(None),
            Some(Value::Bool(_) | Value::Number(_) | Value::Array(_) | Value::Object(_)) | None => None,
        };
        let is = |name: &str| row.get(name).and_then(Value::as_bool);
        let keys = row.get("keys")?.as_array()?.iter().map(|key| key.as_str().filter(|key| valid_secret_name(key)).map(str::to_string)).collect::<Option<Vec<_>>>()?;
        Some(Former {
            host: row.get("host")?.as_str().filter(|host| valid_site_name(host))?.to_string(),
            from: RoomName::parse(row.get("from")?.as_str()?)?,
            answers: is("answers")?,
            shut: words("shut")?,
            waits: words("waits")?,
            files: is("files")?,
            keys,
            runs: is("runs")?,
            asks: is("asks")?,
            mail: is("mail")?,
            over: is("over")?,
        })
    }
}

/// Reads what a server says in the part `before` of its answer: the copies, or why it does not know them.
pub(crate) fn read(proxy: &Value) -> Result<Vec<Former>, String> {
    let unread = || "it did not say what it has from its networks before".to_string();
    match proxy.get("before") {
        Some(Value::Array(rows)) if rows.len() <= MOST => rows.iter().map(Former::from_json).collect::<Option<Vec<_>>>().ok_or_else(unread),
        Some(Value::String(why)) => Err(azlin_sdt::asks::written(&why.chars().take(REASON_MAX).collect::<String>())),
        Some(_) | None => Err(unread()),
    }
}

/// [`read`] the other way.
pub(crate) fn written(before: &Result<Vec<Former>, String>) -> Value {
    match before {
        Ok(rows) => Value::Array(rows.iter().map(Former::to_json).collect()),
        Err(why) => json!(why),
    }
}

impl Listing {
    /// The copies from before of every server that answered whose time is not over, with the name of the server.
    #[must_use]
    pub fn formers(&self) -> Vec<(&str, &Former)> {
        self.formers_and_what_is_left().into_iter().filter(|(_, former)| !former.over).collect()
    }

    /// [`Listing::formers`] and the ones that are over and have something that no site uses.
    #[must_use]
    pub fn formers_and_what_is_left(&self) -> Vec<(&str, &Former)> {
        self.proxies.iter().flat_map(|proxy| proxy.before.iter().flatten().map(|row| (proxy.proxy.as_str(), row))).collect()
    }

    /// The servers that do not say which copies they have from before, and why.
    #[must_use]
    pub fn formers_unknown(&self) -> Vec<(&str, &str)> {
        self.proxies.iter().filter_map(|proxy| Some((proxy.proxy.as_str(), proxy.sites.as_ref().err().or(proxy.before.as_ref().err())?.as_str()))).collect()
    }

    /// The part of the text of `azproxy site list` and `azproxy status` about these copies, for `host` alone when it is given; empty without one.
    #[must_use]
    pub fn formers_text(&self, host: Option<&str>) -> String {
        let mut text = String::new();
        for (name, former) in self.formers_and_what_is_left().into_iter().filter(|(_, former)| host.is_none_or(|host| host == former.host)) {
            text.push_str(&former.line(name));
        }
        for proxy in self.proxies.iter().filter(|proxy| proxy.sites.is_ok()) {
            if let Err(why) = &proxy.before {
                text.push_str(&format!("  {}: which copies it has from the network before is not known: {why}\n", proxy.proxy));
            }
        }
        if text.is_empty() { text } else { format!("From the network before:\n{text}") }
    }
}

#[cfg(test)]
#[path = "former_test.rs"]
mod tests;
