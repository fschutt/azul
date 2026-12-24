//! The connection to a database as the fields of a form: its kind, the server, the port, the database and the user. The model keeps one
//! address of them ([`Connection::address`]); a whole address that is pasted fills all of them ([`read_pasted`]).

use crate::{
    databases::Engine,
    page_link::percent_decode,
    stalwart_plan::Secret,
    words::{Outcome, Words},
};

/// What the fields hold, as it was typed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Connection {
    pub engine: Engine,
    /// The name of the server or its IP address.
    pub server: String,
    /// Empty: the usual one.
    pub port: String,
    /// The name of the database on the server. Turso has none.
    pub database: String,
    /// Who signs in. Turso has nobody.
    pub user: String,
}

impl Default for Connection {
    fn default() -> Connection {
        Connection::empty(Engine::MySql)
    }
}

impl Connection {
    #[must_use]
    pub const fn empty(engine: Engine) -> Connection {
        Connection { engine, server: String::new(), port: String::new(), database: String::new(), user: String::new() }
    }

    /// The address of the fields. It never holds a password.
    ///
    /// # Errors
    ///
    /// The words for the first field that is missing or wrong. An address in the field of the server is one that [`read_pasted`] refuses.
    pub fn address(&self) -> Outcome<String> {
        let server = self.server.trim();
        if server.contains("://") {
            read_pasted(server)?;
        }
        if server.is_empty() {
            return Err(Words::new("azworkspace-databases-server-empty"));
        }
        let (host, typed) = split_port(server);
        let invalid = || Words::new("azworkspace-databases-server-invalid");
        if host.is_empty() || host.starts_with('-') || !host.bytes().all(|b| b.is_ascii_alphanumeric() || b".-:_".contains(&b)) {
            return Err(invalid());
        }
        let port = Some(self.port.trim()).filter(|port| !port.is_empty()).or(typed);
        let usual = self.engine.usual_port();
        let port = match port {
            Some(port) => port.parse::<u16>().ok().filter(|port| *port != 0).ok_or_else(|| Words::new("azworkspace-databases-port-invalid"))?,
            None => usual,
        };
        let host = if host.contains(':') { format!("[{host}]") } else { host.to_ascii_lowercase() };
        match self.engine {
            Engine::LibSql if port == usual => Ok(format!("libsql://{host}")),
            Engine::LibSql => Ok(format!("libsql://{host}:{port}")),
            Engine::Postgres | Engine::MySql => {
                let (database, user) = (self.database.trim(), self.user.trim());
                if database.is_empty() {
                    return Err(Words::new("azworkspace-databases-database-empty"));
                }
                if user.is_empty() {
                    return Err(Words::new("azworkspace-databases-user-empty"));
                }
                Ok(format!("{}://{}@{host}:{port}/{}", self.engine.cli_name(), escaped(user), escaped(database)))
            }
        }
    }

    /// A name for the list, when nobody typed one: the database, and at Turso the first part of the server.
    #[must_use]
    pub fn name(&self) -> String {
        let server = self.server.trim();
        let name = match self.engine {
            Engine::LibSql => server.split('.').next().unwrap_or(server),
            Engine::Postgres | Engine::MySql => self.database.trim(),
        };
        if name.is_empty() { self.engine.label().to_string() } else { name.to_string() }
    }
}

/// What a pasted address says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pasted {
    pub connection: Connection,
    /// The password or the token that stood in it. It goes to the servers and is never kept.
    pub secret: Option<Secret>,
}

/// Reads a whole address as a provider shows it, with the password in it or without.
///
/// # Errors
///
/// It is no address of a kind that a website can use (`-address-invalid`, `-no-postgres`).
pub fn read_pasted(text: &str) -> Outcome<Pasted> {
    let invalid = || Words::new("azworkspace-databases-address-invalid");
    let text = text.trim();
    let (scheme, rest) = text.split_once("://").ok_or_else(invalid)?;
    let engine = Engine::of_scheme(scheme).ok_or_else(invalid)?;
    if !engine.is_offered() {
        return Err(Words::new("azworkspace-databases-no-postgres"));
    }
    let (rest, query) = rest.split_once('?').unwrap_or((rest, ""));
    let (place, database) = rest.split_once('/').unwrap_or((rest, ""));
    let (who, place) = place.rsplit_once('@').map_or((None, place), |(who, place)| (Some(who), place));
    let (user, password) = who.map_or((None, None), |who| who.split_once(':').map_or((Some(who), None), |(user, password)| (Some(user), Some(password))));
    let plain = |text: &str| percent_decode(text).ok_or_else(invalid);
    let mut secret = password.map(plain).transpose()?.filter(|text| !text.is_empty()).map(Secret::from_string);
    for (key, value) in query.split('&').filter_map(|entry| entry.split_once('=')) {
        if secret.is_none() && ["password", "authtoken", "auth_token"].contains(&key.to_ascii_lowercase().as_str()) {
            secret = Some(Secret::from_string(plain(value)?));
        }
    }
    let (server, port) = split_port(place);
    let (user, database) = match engine {
        Engine::LibSql => (String::new(), String::new()),
        Engine::Postgres | Engine::MySql => (plain(user.unwrap_or(""))?, plain(database.trim_end_matches('/'))?),
    };
    Ok(Pasted { connection: Connection { engine, server: server.to_string(), port: port.unwrap_or("").to_string(), database, user }, secret })
}

/// The server and its port: `db.example.org:3306`, `[2001:db8::1]:3306`, or either without a port.
fn split_port(place: &str) -> (&str, Option<&str>) {
    if let Some((host, rest)) = place.strip_prefix('[').and_then(|place| place.split_once(']')) {
        return (host, rest.strip_prefix(':').filter(|port| !port.is_empty()));
    }
    match place.split_once(':') {
        // more than one colon: an IP address of the sixth version without its brackets
        Some((host, port)) if !port.contains(':') => (host, Some(port).filter(|port| !port.is_empty())),
        Some(_) | None => (place, None),
    }
}

/// A name in an address, as azproxy reads it back: letters, digits and `-._~` stay, and every other byte is `%XX`.
fn escaped(text: &str) -> String {
    crate::domain_connect::percent_encode(text).replace('+', "%20")
}

#[cfg(test)]
#[path = "connection_test.rs"]
mod connection_test;
