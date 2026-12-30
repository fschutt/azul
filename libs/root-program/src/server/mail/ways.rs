//! Lists what lets programs into the mailboxes, and ends some of it.
//!
//! What this file relies on, as it was seen on a real mail server of version 1.3.2:
//! - An app password and an API key keep their id (`credentialId`) when another one goes. Their place in the list moves.
//! - Programs that are signed in, rules and scripts are listed for one account at a time.
//! - When a registered program is deleted, the sign-ins that other mailboxes gave it stay, and a token of one still opens its mailbox. So they end first,
//!   and once more after it.

use std::collections::{BTreeMap, BTreeSet};

use azlin_orders::server::{Carried, Place};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};

use super::{
    administrator,
    password::seen,
    sending::{on, Switch},
    Administered, Domain, MailServer, AT_ONCE,
};
use crate::{
    mail::{
        ways::{EndedWays, Found, Id, Kind, Last, Lock, Mailbox, Mailboxes, Named, Next, Page, Registered, Right, Sender, Sends, Way, WholeServer},
        Done, Mark, No,
    },
    server::drive,
    Seen, Shown,
};

/// How many mailboxes one answer has at most.
const PAGE: u32 = 200;
/// How many calls one request has at most. The mail server takes 16.
const CALLS: usize = 16;
/// How many accounts are listed at once when all of them are needed, and how often. The mail server gives no more than 500.
const ACCOUNTS: usize = 500;
const LISTS: usize = 2000;
/// How long the list in an answer can get, in bytes. The app reads 1 MiB.
const ANSWER_MOST: usize = 700 << 10;
/// How long one part of it can get. A mailbox with more ways in than this is not listed as one that has only some of them.
const PART_MOST: usize = 100 << 10;
const ROUTES: &str = "x:MtaRoute/get";
const ROLES: &str = "x:Role/get";

#[derive(Deserialize)]
struct Ids {
    ids: Vec<String>,
}

#[derive(Deserialize)]
struct Listed {
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default, rename = "domainId")]
    domain: String,
    #[serde(default)]
    description: Option<String>,
    /// `User` for a mailbox.
    #[serde(default, rename = "@type")]
    kind: String,
    /// A group has none.
    #[serde(default)]
    credentials: Option<BTreeMap<String, Held>>,
    #[serde(default)]
    roles: Option<Roles>,
    #[serde(default)]
    permissions: Option<Permissions>,
}

/// `{"@type": "User"}`, or `{"@type": "Custom", "roleIds": {"r7": true}}`
#[derive(Deserialize)]
struct Roles {
    #[serde(rename = "@type")]
    kind: String,
    #[serde(default, rename = "roleIds")]
    ids: BTreeMap<String, Value>,
}

/// `{"@type": "Inherit"}`, or `{"@type": "Merge", "enabledPermissions": {"impersonate": true}}`
#[derive(Deserialize)]
struct Permissions {
    #[serde(rename = "@type")]
    kind: String,
    #[serde(default, rename = "enabledPermissions")]
    more: BTreeMap<String, Value>,
}

/// A role that an account can have.
#[derive(Deserialize)]
struct RoleOf {
    id: String,
    #[serde(default)]
    description: Option<String>,
}

/// A password, an app password, an API key or a passkey.
#[derive(Deserialize)]
struct Held {
    #[serde(rename = "@type")]
    kind: String,
    #[serde(default, rename = "credentialId")]
    id: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default, rename = "createdAt")]
    made: Option<String>,
}

/// The sign-in of a program.
#[derive(Deserialize)]
struct Grant {
    id: String,
    #[serde(default, rename = "clientId")]
    client: String,
    #[serde(default, rename = "clientName")]
    name: Option<String>,
    #[serde(default, rename = "createdAt")]
    made: Option<String>,
}

/// A registered program.
#[derive(Deserialize)]
struct Client {
    id: String,
    #[serde(rename = "clientId")]
    client: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    contacts: Option<BTreeMap<String, Value>>,
    #[serde(default, rename = "createdAt")]
    made: Option<String>,
}

#[derive(Deserialize)]
struct Rule {
    #[serde(rename = "isEnabled", default = "on")]
    is: Switch,
    #[serde(default)]
    actions: Value,
}

#[derive(Deserialize)]
struct Script {
    #[serde(rename = "isActive")]
    is: Switch,
    #[serde(default)]
    name: Option<String>,
}

#[derive(Deserialize)]
struct CatchAll {
    name: String,
    #[serde(default, rename = "catchAllAddress")]
    to: Option<String>,
}

/// A mailing list, a hook or a script of the server.
#[derive(Deserialize)]
struct Thing {
    id: String,
    #[serde(default, rename = "emailAddress")]
    address: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    recipients: Option<BTreeMap<String, Value>>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    hostname: Option<String>,
}

/// Where the mail goes that leaves the server.
#[derive(Deserialize)]
struct Route {
    id: String,
    /// `Local` and `Mx` for the mail that goes to the server of its address, and `Relay` for the mail that goes to another one first.
    #[serde(rename = "@type")]
    kind: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    host: Option<String>,
}

fn id(text: &str) -> Result<Id, No> {
    Id::try_from(text.to_string()).map_err(|_| No::Answer)
}

fn made(text: &Option<String>) -> Seen<Shown> {
    text.as_deref().map_or(Seen::NotKnown, |text| Seen::Known(text.into()))
}

/// The first of these that says something.
fn name<'a>(names: impl IntoIterator<Item = Option<&'a str>>) -> Shown {
    names.into_iter().flatten().find(|name| !name.trim().is_empty()).unwrap_or("").into()
}

fn length(of: &impl Serialize) -> usize {
    serde_json::to_vec(of).map_or(usize::MAX, |text| text.len())
}

/// A part of an answer. One that is too long is not known: a list with some of its lines left out looks whole.
fn part<T: Serialize, E>(part: Result<T, E>) -> Seen<T> {
    part.map_or(Seen::NotKnown, |part| if length(&part) <= PART_MOST { Seen::Known(part) } else { Seen::NotKnown })
}

/// The domains of this server.
struct Domains(BTreeSet<String>);

impl Domains {
    fn of(names: impl Iterator<Item = String>) -> Domains {
        Domains(names.map(|name| name.to_ascii_lowercase()).collect())
    }

    /// The addresses that are not on this server.
    fn away<'a>(&self, addresses: impl Iterator<Item = &'a String>) -> Vec<Shown> {
        let is_here = |address: &str| address.rsplit_once('@').is_some_and(|(_, domain)| self.0.contains(&domain.to_ascii_lowercase()));
        addresses.filter(|address| !is_here(address)).map(|address| address.as_str().into()).collect()
    }
}

impl Listed {
    /// Its app passwords, API keys and passkeys.
    fn held(&self) -> Result<Vec<Found>, No> {
        let mut all = Vec::new();
        for held in self.credentials.iter().flat_map(BTreeMap::values) {
            let of = |held: &Held| Ok::<_, No>((id(&self.id)?, id(held.id.as_deref().unwrap_or(""))?));
            let way = match held.kind.as_str() {
                "Password" => continue,
                "AppPassword" => of(held).map(|(mailbox, id)| Way::AppPassword { mailbox, id })?,
                "ApiKey" => of(held).map(|(mailbox, id)| Way::ApiKey { mailbox, id })?,
                "Passkey" => of(held).map(|(mailbox, id)| Way::Passkey { mailbox, id })?,
                // a way in that this version does not know
                _ => return Err(No::Answer),
            };
            all.push(Found { way, name: name([held.description.as_deref()]), made: made(&held.made) });
        }
        Ok(all)
    }

    /// What it may do more than a new one. `names` has the names of the roles.
    fn rights(&self, names: &BTreeMap<String, Shown>) -> Result<BTreeSet<Right>, No> {
        let (Some(roles), Some(permissions)) = (&self.roles, &self.permissions) else { return Err(No::Answer) };
        let mut all = BTreeSet::new();
        match roles.kind.as_str() {
            // the second one is what a group has
            "User" | "Default" => {}
            "Admin" => _ = all.insert(Right::Admin),
            "Custom" => all.extend(roles.ids.keys().map(|id| Right::Role(names.get(id).cloned().unwrap_or_else(|| id.as_str().into())))),
            // a kind that this version does not know
            _ => return Err(No::Answer),
        }
        match permissions.kind.as_str() {
            "Inherit" => {}
            "Merge" | "Replace" => all.extend(permissions.more.keys().map(|name| Right::Permission(name.as_str().into()))),
            _ => return Err(No::Answer),
        }
        Ok(all)
    }
}

fn program(mailbox: &str, grant: &Grant) -> Result<Way, No> {
    Ok(Way::Program { mailbox: id(mailbox)?, id: id(&grant.id)? })
}

/// Where the rules and scripts that are on send mail.
fn sends(domains: &Domains, rules: Vec<Rule>, scripts: Vec<Script>) -> Result<Vec<Sends>, No> {
    let mut all = Vec::new();
    for rule in rules.iter().filter(|rule| rule.is == Switch::On) {
        let redirect = match rule.actions.get("redirect") {
            None | Some(Value::Null) => continue,
            Some(redirect) => redirect.get("addresses").and_then(Value::as_object).ok_or(No::Answer)?,
        };
        let to = domains.away(redirect.keys());
        if !to.is_empty() {
            all.push(Sends::Rule { to });
        }
    }
    all.extend(scripts.iter().filter(|script| script.is == Switch::On).map(|script| Sends::Script { name: name([script.name.as_deref()]) }));
    Ok(all)
}

impl Administered<'_> {
    /// What `method` lists for each of these accounts, in their order.
    fn each<T: DeserializeOwned>(&self, method: &str, accounts: &[&str]) -> Result<Vec<Result<Vec<T>, No>>, No> {
        let mut all = Vec::with_capacity(accounts.len());
        for some in accounts.chunks(CALLS) {
            let calls: Vec<Value> = some.iter().map(|account| json!([method, { "accountId": account, "ids": null }, account])).collect();
            let mut answers = self.ask(&Value::Array(calls))?;
            all.extend(some.iter().map(|account| answers.list(method, account)));
        }
        Ok(all)
    }

    pub(super) fn mailboxes(&self, page: &Page) -> Result<Mailboxes, No> {
        // the last one of the page before is asked for again, because it says whether the numbers are still the same
        let (position, before) = match page {
            Page::First => (0, None),
            Page::Behind(last) => (last.number, Some(last.id.as_str())),
        };
        let limit = PAGE + u32::from(before.is_some());
        let mut answers = self.ask(&json!([
            ["x:Domain/get", { "ids": null, "properties": ["name"] }, "d"],
            ["x:Account/query", { "position": position, "limit": limit }, "q"],
            ["x:Account/get", {
                "#ids": { "resultOf": "q", "name": "x:Account/query", "path": "/ids" },
                "properties": ["name", "domainId", "description", "credentials", "roles", "permissions", "@type"],
            }, "a"],
            [ROLES, { "ids": null, "properties": ["description"] }, "o"],
        ]))?;
        let names: Vec<Domain> = answers.list("x:Domain/get", "d")?;
        let asked = answers.take::<Ids>("x:Account/query", "q")?.ids;
        let mut accounts: BTreeMap<String, Listed> = answers.list::<Listed>("x:Account/get", "a")?.into_iter().map(|account| (account.id.clone(), account)).collect();
        // without a name the id of a role is shown
        let roles: Vec<RoleOf> = answers.list(ROLES, "o").unwrap_or_default();
        let roles: BTreeMap<String, Shown> = roles.iter().map(|role| (role.id.clone(), name([role.description.as_deref(), Some(role.id.as_str())]))).collect();
        if before.is_some_and(|before| asked.first().map(String::as_str) != Some(before)) {
            return Ok(Mailboxes { list: Vec::new(), next: Next::Moved });
        }
        // the next page begins behind the last one of this page, so the order is that of the question
        let accounts: Vec<Listed> = asked.iter().map(|id| accounts.remove(id).ok_or(No::Answer)).collect::<Result<_, _>>()?;
        let skipped = usize::from(before.is_some());
        let domains = Domains::of(names.iter().map(|domain| domain.name.clone()));

        // a mailbox without a password can still have a rule that sends its mail on
        let has_ways = |account: &&Listed| account.kind == "User" || account.credentials.as_ref().is_some_and(|held| !held.is_empty());
        let with_ways: Vec<&str> = accounts.iter().filter(has_ways).map(|account| account.id.as_str()).collect();
        let grants = self.each::<Grant>("x:OAuthGrant/get", &with_ways)?;
        let rules = self.each::<Rule>("x:MailRule/get", &with_ways)?;
        let scripts = self.each::<Script>("SieveScript/get", &with_ways)?;
        let mut more = BTreeMap::new();
        for (((account, grants), rules), scripts) in with_ways.iter().zip(grants).zip(rules).zip(scripts) {
            more.insert(*account, (grants, rules.and_then(|rules| sends(&domains, rules, scripts?))));
        }

        let mut list = Vec::new();
        let mut room = ANSWER_MOST;
        for account in accounts.iter().skip(skipped) {
            // a group has neither programs nor rules
            let (grants, sends) = more.remove(account.id.as_str()).unwrap_or((Ok(Vec::new()), Ok(Vec::new())));
            let ways = || -> Result<Vec<Found>, No> {
                let mut ways = account.held()?;
                for grant in grants? {
                    let name = name([grant.name.as_deref(), Some(grant.client.as_str())]);
                    ways.push(Found { way: program(&account.id, &grant)?, name, made: made(&grant.made) });
                }
                Ok(ways)
            };
            let domain = names.iter().find(|domain| domain.id == account.domain).map_or("", |domain| domain.name.as_str());
            let mailbox = Mailbox {
                address: format!("{}@{domain}", account.name).to_lowercase().into(),
                lock: account.description.as_deref().and_then(Mark::of).map_or(Lock::None, Lock::With),
                ways: part(ways()),
                rights: part(account.rights(&roles)),
                sends: part(sends),
            };
            // the first one always has room: its parts are shorter than the whole
            let Some(left) = room.checked_sub(length(&mailbox)) else { break };
            room = left;
            list.push(mailbox);
        }
        let come = skipped + list.len();
        let next = match come.checked_sub(1) {
            Some(at) if come < asked.len() || asked.len() >= limit as usize => {
                let number = u32::try_from(at).ok().and_then(|at| position.checked_add(at)).ok_or(No::Answer)?;
                Next::Behind(Last { number, id: id(&asked[at])? })
            }
            Some(_) | None => Next::End,
        };
        Ok(Mailboxes { list, next })
    }

    pub(super) fn whole_server(&self, place: &Place) -> Result<WholeServer, No> {
        let all = json!({ "ids": null });
        let things = [
            (Kind::List, "x:MailingList/get"),
            (Kind::Hook, "x:MtaHook/get"),
            (Kind::Milter, "x:MtaMilter/get"),
            (Kind::WebHook, "x:WebHook/get"),
            (Kind::Script, "x:SieveSystemScript/get"),
        ];
        let mut calls = vec![json!(["x:OAuthClient/get", all, "r"]), json!(["x:Domain/get", all, "d"])];
        calls.extend(things.iter().map(|(_, method)| json!([method, all, method])));
        // a relay has a password in it, which is not asked for
        calls.push(json!([ROUTES, { "ids": null, "properties": ["@type", "name", "description", "host"] }, "o"]));
        let mut answers = self.ask(&Value::Array(calls))?;
        // without the domains nobody can say what is elsewhere
        let names: Vec<CatchAll> = answers.list("x:Domain/get", "d")?;
        let domains = Domains::of(names.iter().map(|domain| domain.name.clone()));

        let caught = names.iter().filter_map(|domain| {
            let to = domain.to.as_deref().filter(|to| !to.is_empty())?;
            Some(Sender { name: format!("*@{}", domain.name).into(), to: vec![to.into()] })
        });
        let mut sends: BTreeMap<Kind, Seen<Vec<Sender>>> = BTreeMap::from([(Kind::CatchAll, part(Ok::<_, No>(caught.collect())))]);
        for (kind, method) in things {
            sends.insert(kind, part(answers.list::<Thing>(method, method).map(|list| list.iter().filter_map(|thing| thing.sender(kind, &domains)).collect())));
        }
        sends.insert(Kind::Relay, part(answers.list::<Route>(ROUTES, "o").map(|list| list.iter().filter_map(Route::sender).collect())));
        sends.insert(Kind::Copy, part(drive::copies(place)));
        let registered: Result<Vec<Registered>, No> = answers.list::<Client>("x:OAuthClient/get", "r").and_then(|list| list.iter().map(Client::shown).collect());
        Ok(WholeServer { administrator: part(administrator::current(place)), registered: part(registered), sends })
    }

    /// All accounts that are a mailbox.
    fn all_mailboxes(&self) -> Result<Vec<String>, No> {
        #[derive(Deserialize)]
        struct Account {
            id: String,
            #[serde(rename = "@type")]
            kind: String,
        }
        let mut all = BTreeSet::new();
        // the last one of the page before, with its number. As in `mailboxes`, the next page has to begin with it
        let mut last: Option<(usize, String)> = None;
        for _ in 0..LISTS {
            let position = last.as_ref().map_or(0, |(number, _)| *number);
            let mut answers = self.ask(&json!([
                ["x:Account/query", { "position": position, "limit": ACCOUNTS }, "q"],
                ["x:Account/get", { "#ids": { "resultOf": "q", "name": "x:Account/query", "path": "/ids" }, "properties": ["@type"] }, "a"],
            ]))?;
            let asked = answers.take::<Ids>("x:Account/query", "q")?.ids;
            let accounts: Vec<Account> = answers.list("x:Account/get", "a")?;
            if accounts.len() != asked.len() || last.as_ref().is_some_and(|(_, before)| asked.first() != Some(before)) {
                return Err(No::Answer);
            }
            all.extend(accounts.into_iter().filter(|account| account.kind == "User").map(|account| account.id));
            match asked.last() {
                Some(id) if asked.len() >= ACCOUNTS => last = Some((position + ACCOUNTS - 1, id.clone())),
                Some(_) | None => return Ok(all.into_iter().collect()),
            }
        }
        Err(No::Answer)
    }

    /// The sign-ins of these registered programs at all mailboxes, by their client ids.
    fn signed_in(&self, clients: &BTreeSet<String>) -> Result<BTreeSet<Way>, No> {
        let mailboxes = self.all_mailboxes()?;
        let mailboxes: Vec<&str> = mailboxes.iter().map(String::as_str).collect();
        let mut all = BTreeSet::new();
        for (mailbox, grants) in mailboxes.iter().zip(self.each::<Grant>("x:OAuthGrant/get", &mailboxes)?) {
            for grant in grants?.iter().filter(|grant| clients.contains(&grant.client)) {
                all.insert(program(mailbox, grant)?);
            }
        }
        Ok(all)
    }

    /// Asks the mail server to delete these. Whether it did is asked afterwards.
    fn delete(&self, ways: &BTreeSet<Way>) -> Result<(), No> {
        let mut by: BTreeMap<(&str, &str), Vec<&str>> = BTreeMap::new();
        for way in ways {
            let (method, mailbox, id) = match way {
                Way::AppPassword { mailbox, id } => ("x:AppPassword/set", mailbox.as_str(), id),
                Way::ApiKey { mailbox, id } => ("x:ApiKey/set", mailbox.as_str(), id),
                Way::Passkey { mailbox, id } => ("x:Passkey/set", mailbox.as_str(), id),
                Way::Program { mailbox, id } => ("x:OAuthGrant/set", mailbox.as_str(), id),
                Way::Registered { id } => ("x:OAuthClient/set", "", id),
            };
            by.entry((method, mailbox)).or_default().push(id.as_str());
        }
        for ((method, mailbox), ids) in by {
            for some in ids.chunks(AT_ONCE) {
                let what = if mailbox.is_empty() { json!({ "destroy": some }) } else { json!({ "accountId": mailbox, "destroy": some }) };
                self.ask(&json!([[method, what, "e"]]))?;
            }
        }
        Ok(())
    }

    /// Which of these are there, and when each was made.
    fn there(&self, ways: &BTreeSet<Way>) -> Result<BTreeMap<Way, Seen<Shown>>, No> {
        let mut found = BTreeMap::new();
        let (mut held, mut signed_in, mut registered) = (BTreeSet::new(), BTreeSet::new(), false);
        for way in ways {
            match way {
                Way::AppPassword { mailbox, .. } | Way::ApiKey { mailbox, .. } | Way::Passkey { mailbox, .. } => _ = held.insert(mailbox.as_str()),
                Way::Program { mailbox, .. } => _ = signed_in.insert(mailbox.as_str()),
                Way::Registered { .. } => registered = true,
            }
        }
        let held: Vec<&str> = held.into_iter().collect();
        for some in held.chunks(AT_ONCE) {
            let mut answers = self.ask(&json!([["x:Account/get", { "ids": some, "properties": ["credentials"] }, "a"]]))?;
            for account in answers.list::<Listed>("x:Account/get", "a")? {
                found.extend(account.held()?.into_iter().map(|found| (found.way, found.made)));
            }
        }
        // a mailbox that is gone has no programs any more, and nobody can ask about it
        let mut are_there = BTreeSet::new();
        for some in signed_in.iter().copied().collect::<Vec<_>>().chunks(AT_ONCE) {
            let mut answers = self.ask(&json!([["x:Account/get", { "ids": some, "properties": ["name"] }, "a"]]))?;
            are_there.extend(answers.list::<Listed>("x:Account/get", "a")?.into_iter().map(|account| account.id));
        }
        let signed_in: Vec<&str> = signed_in.into_iter().filter(|mailbox| are_there.contains(*mailbox)).collect();
        for (mailbox, grants) in signed_in.iter().zip(self.each::<Grant>("x:OAuthGrant/get", &signed_in)?) {
            for grant in grants? {
                found.insert(program(mailbox, &grant)?, made(&grant.made));
            }
        }
        if registered {
            for client in self.clients()? {
                found.insert(Way::Registered { id: id(&client.id)? }, made(&client.made));
            }
        }
        found.retain(|way, _| ways.contains(way));
        Ok(found)
    }

    fn clients(&self) -> Result<Vec<Client>, No> {
        self.ask(&json!([["x:OAuthClient/get", { "ids": null }, "c"]]))?.list("x:OAuthClient/get", "c")
    }

    /// Ends the sign-ins of these registered programs at all mailboxes, and answers with the ones that stay.
    fn end_signed_in(&self, clients: &BTreeSet<String>) -> Result<BTreeSet<Way>, No> {
        self.delete(&self.signed_in(clients)?)?;
        self.signed_in(clients)
    }

    /// Ends these, and answers with what still lets a program in. `clients` are the client ids of the registered programs among them.
    fn end(&self, ways: &BTreeSet<Way>, clients: &BTreeSet<String>) -> Result<BTreeSet<Way>, No> {
        let (registered, others): (BTreeSet<Way>, BTreeSet<Way>) = ways.iter().cloned().partition(|way| matches!(way, Way::Registered { .. }));
        self.delete(&others)?;
        let mut still: BTreeSet<Way> = self.there(&others)?.into_keys().collect();
        // a registered program that the mail server does not have is gone already
        if clients.is_empty() {
            return Ok(still);
        }
        let left = self.end_signed_in(clients)?;
        // once the program is gone, nobody can tell which sign-ins were its own
        if left.is_empty() {
            self.delete(&registered)?;
            // one that came in between
            still.extend(self.end_signed_in(clients)?);
        }
        still.extend(left);
        still.extend(self.there(&registered)?.into_keys());
        Ok(still)
    }
}

impl Thing {
    fn sender(&self, kind: Kind, domains: &Domains) -> Option<Sender> {
        let to = match kind {
            // a list with members of this server alone sends nothing elsewhere
            Kind::List => match domains.away(self.recipients.iter().flat_map(BTreeMap::keys)) {
                away if away.is_empty() => return None,
                away => away,
            },
            Kind::CatchAll | Kind::Hook | Kind::Milter | Kind::WebHook | Kind::Script | Kind::Relay | Kind::Copy => {
                [&self.url, &self.hostname].into_iter().flatten().filter(|to| !to.is_empty()).map(|to| to.as_str().into()).collect()
            }
        };
        Some(Sender { name: name([self.address.as_deref(), self.name.as_deref(), self.description.as_deref(), Some(self.id.as_str())]), to })
    }
}

impl Route {
    fn sender(&self) -> Option<Sender> {
        if ["Local", "Mx"].contains(&self.kind.as_str()) {
            return None;
        }
        let to = self.host.iter().filter(|host| !host.is_empty()).map(|host| host.as_str().into()).collect();
        // the name of ours is `relay-5f0c...-0`, and the description says whose mail it is
        Some(Sender { name: name([self.description.as_deref(), self.name.as_deref(), Some(self.id.as_str())]), to })
    }
}

impl Client {
    fn shown(&self) -> Result<Registered, No> {
        Ok(Registered {
            id: id(&self.id)?,
            name: name([self.description.as_deref(), Some(self.client.as_str())]),
            contacts: self.contacts.iter().flat_map(BTreeMap::keys).map(|contact| contact.as_str().into()).collect(),
            made: made(&self.made),
        })
    }
}

/// Ends the ways in that the order names. What the answer says comes from a look afterwards, and not from what the mail server said to each change.
pub(super) fn end(server: &dyn MailServer, place: &Place, named: &BTreeSet<Named>) -> Carried<Done, No> {
    let ready = || -> Result<_, No> {
        let mail = Administered::new(server, place)?;
        let there = mail.there(&named.iter().map(|named| named.way.clone()).collect())?;
        // the number of one that is gone can be the one of somebody else's by now
        let ways: BTreeSet<Way> = named.iter().filter(|named| there.get(&named.way) == Some(&named.made)).map(|named| named.way.clone()).collect();
        let is_named = |client: &Client| ways.iter().any(|way| matches!(way, Way::Registered { id } if id.as_str() == client.id));
        let clients: BTreeSet<String> = mail.clients()?.into_iter().filter(is_named).map(|client| client.client).collect();
        Ok((mail, ways, clients))
    };
    match ready() {
        Ok((mail, ways, clients)) => Carried::Done(Done::EndedWays(EndedWays { still: seen(mail.end(&ways, &clients)) })),
        Err(no) => Carried::No(no),
    }
}

#[cfg(test)]
#[path = "ways_test.rs"]
mod ways_test;
