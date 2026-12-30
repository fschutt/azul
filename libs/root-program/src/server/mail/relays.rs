//! The relays of the mail server.
//!
//! Each order makes new routes under new names and then turns the mail over to them with one change, so the mail never meets half of an order:
//!
//! ```text
//! SetRelays [example.org through smtp.example.net]
//!   -> x:MtaTlsStrategy/set       create  relay-5f0c...-starttls
//!   -> x:MtaRoute/set             create  relay-5f0c...-0, with the password
//!   -> x:MtaOutboundStrategy/set  update  the mail of example.org goes through relay-5f0c...-0
//!   -> x:Action/set               create  ReloadSettings
//!   -> x:MtaRoute/set             destroy the routes of the last order, with their passwords
//! ```

use std::collections::BTreeMap;

use azlin_orders::{
    server::{Carried, Place},
    Left, Rng,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::{random, Administered, Changed, MailServer};
use crate::mail::{
    relays::{OldRelays, Relay, Relays, Tls},
    Done, No,
};

/// How the descriptions of our routes begin. Others belong to the owner of the server and stay.
const OURS: &str = "Azlin Workspace: ";
const ROUTES: &str = "x:MtaRoute";
const STRATEGIES: &str = "x:MtaTlsStrategy";

/// Something that this program made in the settings of the mail server.
pub(super) struct Made {
    of: &'static str,
    pub(super) id: String,
}

#[derive(Deserialize)]
struct Described {
    id: String,
    #[serde(default)]
    description: Option<String>,
}

#[derive(Serialize)]
#[serde(tag = "@type")]
enum Route<'a> {
    #[serde(rename_all = "camelCase")]
    Relay {
        name: &'a str,
        description: &'a str,
        host: String,
        port: u16,
        protocol: &'static str,
        implicit_tls: bool,
        allow_invalid_certs: bool,
        auth: SignIn<'a>,
    },
}

#[derive(Serialize)]
#[serde(tag = "@type")]
enum SignIn<'a> {
    Basic { username: &'a str, secret: Secret<'a> },
}

#[derive(Serialize)]
#[serde(tag = "@type")]
enum Secret<'a> {
    Value { secret: &'a str },
}

#[derive(Deserialize)]
struct Destroyed {
    destroyed: Option<Vec<String>>,
}

/// Why nothing was made.
pub(super) enum NotMade {
    No(No),
    /// It may be there.
    NotKnown,
}

pub(super) fn create(what: impl Serialize) -> impl Serialize {
    BTreeMap::from([("create", BTreeMap::from([("new", what)]))])
}

impl Administered<'_> {
    /// Makes one object, and says which id it has.
    pub(super) fn make(&self, of: &'static str, what: impl Serialize) -> Result<Made, NotMade> {
        let not = |changed| match changed {
            Changed::No(no) => NotMade::No(no),
            Changed::Made | Changed::NotKnown => NotMade::NotKnown,
        };
        let changes = self.send(&format!("{of}/set"), create(what)).map_err(not)?;
        let id = changes.created.as_ref().and_then(|all| all.get("new")?.get("id")?.as_str().map(str::to_string));
        match (changes.of("new"), id) {
            (Changed::Made, Some(id)) => Ok(Made { of, id }),
            (changed, _) => Err(not(changed)),
        }
    }

    /// Takes these out of the settings of the mail server.
    fn unmake(&self, made: &[Made]) -> OldRelays {
        // the routes first: they have the passwords
        let gone = [ROUTES, STRATEGIES].map(|of| {
            let ids: Vec<&str> = made.iter().filter(|made| made.of == of).map(|made| made.id.as_str()).collect();
            if ids.is_empty() {
                return OldRelays::Gone;
            }
            let call = format!("{of}/set");
            let answer = self.ask(&json!([[call, { "destroy": ids }, "s"]])).and_then(|mut answers| answers.take::<Destroyed>(&call, "s"));
            match answer {
                Ok(Destroyed { destroyed: Some(gone) }) if ids.iter().all(|id| gone.iter().any(|gone| gone == id)) => OldRelays::Gone,
                Ok(_) | Err(_) => OldRelays::Stay,
            }
        });
        if gone == [OldRelays::Gone, OldRelays::Gone] { OldRelays::Gone } else { OldRelays::Stay }
    }

    /// Everything that an order of before made.
    fn ours(&self) -> Result<Vec<Made>, No> {
        let asked = json!({ "ids": null, "properties": ["description"] });
        let mut answers = self.ask(&json!([[format!("{ROUTES}/get"), asked, "r"], [format!("{STRATEGIES}/get"), asked, "t"]]))?;
        let mut ours = Vec::new();
        for (of, mark) in [(ROUTES, "r"), (STRATEGIES, "t")] {
            let all: Vec<Described> = answers.list(&format!("{of}/get"), mark)?;
            ours.extend(all.into_iter().filter(|one| one.description.as_deref().is_some_and(|text| text.starts_with(OURS))).map(|one| Made { of, id: one.id }));
        }
        Ok(ours)
    }
}

/// The names of what one order makes.
struct Names(String);

impl Names {
    fn new(rng: &mut dyn Rng) -> Result<Names, No> {
        Ok(Names(format!("relay-{:016x}", u64::from_be_bytes(*random::<8>(rng)?))))
    }

    fn route(&self, number: usize) -> String {
        format!("{}-{number}", self.0)
    }

    fn strategy(&self, tls: Tls) -> String {
        match tls {
            Tls::StartTls => format!("{}-starttls", self.0),
            Tls::FromTheStart => format!("{}-tls", self.0),
        }
    }
}

fn strategy(names: &Names, tls: Tls) -> Value {
    json!({
        "name": names.strategy(tls),
        "description": format!("{OURS}the connection to a relay"),
        "startTls": match tls {
            Tls::StartTls => "require",
            // the connection is protected before the first word
            Tls::FromTheStart => "optional",
        },
        "allowInvalidCerts": false,
    })
}

/// Which mail goes where. The rules exclude one another, so their order does not matter.
///
/// These are expressions of the mail server. A domain is a [`crate::names::DnsName`], and no character of one ends the quotes that it stands in.
fn turned_over(relays: &Relays, names: &Names) -> Value {
    let mut route = Map::from_iter([("0".to_string(), json!({ "if": "is_local_domain(rcpt_domain)", "then": "'local'" }))]);
    let mut tls = Map::new();
    // a connection that could not be protected is tried again without a look at the certificate, but never the one to a relay
    let mut without = String::from("retry_num > 0 && last_error == 'tls'");
    for (number, relay) in relays.iter().enumerate() {
        let domain = &relay.domain;
        let to = json!({ "if": format!("!is_local_domain(rcpt_domain) && sender_domain == '{domain}'"), "then": format!("'{}'", names.route(number)) });
        route.insert((number + 1).to_string(), to);
        tls.insert(number.to_string(), json!({ "if": format!("sender_domain == '{domain}'"), "then": format!("'{}'", names.strategy(relay.tls)) }));
        without.push_str(&format!(" && sender_domain != '{domain}'"));
    }
    tls.insert(tls.len().to_string(), json!({ "if": without, "then": "'invalid-tls'" }));
    json!({ "update": { "singleton": {
        "route": { "match": route, "else": "'mx'" },
        "tls": { "match": tls, "else": "'default'" },
    } } })
}

/// Makes what the new rules name. What was made stays in `made` also when it stops.
fn make_all(mail: &Administered<'_>, relays: &Relays, names: &Names, made: &mut Vec<Made>) -> Result<(), NotMade> {
    for tls in [Tls::StartTls, Tls::FromTheStart] {
        if relays.iter().any(|relay| relay.tls == tls) {
            made.push(mail.make(STRATEGIES, strategy(names, tls))?);
        }
    }
    for (number, Relay { domain, host, port, tls, user, password }) in relays.iter().enumerate() {
        let (name, description) = (names.route(number), format!("{OURS}the mail of {domain} through {host}"));
        let route = Route::Relay {
            name: &name,
            description: &description,
            host: host.to_string(),
            port: port.get(),
            protocol: "smtp",
            implicit_tls: *tls == Tls::FromTheStart,
            allow_invalid_certs: false,
            auth: SignIn::Basic { username: user, secret: Secret::Value { secret: password.expose() } },
        };
        made.push(mail.make(ROUTES, route)?);
    }
    Ok(())
}

pub(super) fn set(server: &dyn MailServer, place: &Place, relays: &Relays, rng: &mut dyn Rng) -> Carried<Done, No> {
    let ready = |rng: &mut dyn Rng| -> Result<_, No> {
        let mail = Administered::new(server, place)?;
        let old = mail.ours()?;
        Ok((mail, old, Names::new(rng)?))
    };
    let (mail, old, names) = match ready(rng) {
        Ok(ready) => ready,
        Err(no) => return Carried::No(no),
    };
    let mut made = Vec::new();
    // the mail still goes its old ways, so what was made can go again
    let back = |why, made: &[Made]| match mail.unmake(made) {
        OldRelays::Gone if made.is_empty() => Carried::No(why),
        OldRelays::Gone => Carried::Stopped { why, left: Left::AsBefore },
        OldRelays::Stay => Carried::Stopped { why, left: Left::Changed },
    };
    match make_all(&mail, relays, &names, &mut made) {
        Ok(()) => {}
        Err(NotMade::No(why)) => return back(why, &made),
        // the next order takes it out: it is not in the list of that one
        Err(NotMade::NotKnown) => return Carried::NotSeen,
    }
    match mail.set("x:MtaOutboundStrategy/set", "singleton", turned_over(relays, &names)) {
        Changed::Made => {}
        Changed::No(why) => return back(why, &made),
        Changed::NotKnown => return Carried::NotSeen,
    }
    match mail.set("x:Action/set", "new", create(json!({ "@type": "ReloadSettings" }))) {
        Changed::Made => Carried::Done(Done::Relays(mail.unmake(&old))),
        // it goes on with the old rules until it starts again, so their routes stay
        Changed::No(_) | Changed::NotKnown => Carried::Stopped { why: No::NotReloaded, left: Left::Changed },
    }
}

#[cfg(test)]
#[path = "relays_test.rs"]
mod relays_test;
