//! The functions of the site, and what each of them holds.
//!
//! A function has its own settings, and the program that runs is the same for all of them. So a fault in one of them gives
//! away what that one holds, and the table here ([`Function::settings`]) says how little that is. The two that matter most:
//!
//! ```text
//!                          reads what a stranger sent   a key that signs   the network
//!  pay.heard.stripe        yes                          -                  only its own database
//!  pay.sign                -                            yes                -
//! ```
//!
//! `azproxy.json` of a site is what gives a function its settings. [`rules`] says where one differs from the table: the test
//! asks it about the file in `site`, and `azlin-pay check azproxy.json` about the one of an operator.

use std::collections::{BTreeMap, BTreeSet};

use azlin_token::providers::Part;
use serde_json::Value;

/// A payment company, or somebody else who tells that money came.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Company {
    Stripe,
    GoCardless,
    Komoju,
    DLocal,
    /// `azctl payments cash activate`: the operator opened a letter.
    Operator,
}

impl Company {
    pub const ALL: [Company; 5] = [
        Company::Stripe,
        Company::GoCardless,
        Company::Komoju,
        Company::DLocal,
        Company::Operator,
    ];

    /// Its name in the payments (`azlin_token::providers`).
    #[must_use]
    pub const fn provider(self) -> &'static str {
        match self {
            Company::Stripe => "stripe",
            Company::GoCardless => "gocardless",
            Company::Komoju => "komoju",
            Company::DLocal => "dlocal",
            Company::Operator => "provider",
        }
    }

    /// The headers that its signature is in.
    #[must_use]
    pub const fn headers(self) -> &'static [&'static str] {
        match self {
            Company::Stripe => &["stripe-signature"],
            Company::GoCardless => &["webhook-signature"],
            Company::Komoju => &["x-komoju-signature"],
            Company::DLocal => &["x-date", "authorization"],
            Company::Operator => &["x-provider-signature"],
        }
    }

    const fn word(self) -> &'static str {
        match self {
            Company::Stripe => "stripe",
            Company::GoCardless => "gocardless",
            Company::Komoju => "komoju",
            Company::DLocal => "dlocal",
            Company::Operator => "operator",
        }
    }
}

/// A function of the site.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Function {
    /// What can be paid with, and how much it is.
    Offers,
    /// Begins an order.
    Begin,
    /// How an order stands.
    Order,
    /// Another way to pay for an order, or its end.
    Change,
    /// The tokens for the months that an order paid.
    Tokens,
    /// Gives an account the month of a token or of a voucher.
    Redeem,
    /// What an account has.
    Account,
    /// The credits of the machines that build.
    Credits,
    /// Takes what a payment company sends.
    Heard(Company),
    /// A step of `azctl pay deliver`.
    Settle,
    /// Signs an entitlement.
    Sign,
}

/// The books: the databases, the seal of their rows, and the root key that vouches for the prices.
///
/// Each token has to write, also the one of a function that seems only to read: `offers` keeps the highest number of the prices that
/// it has seen, so that nobody shows it older ones later, and `order` ends a letter with cash that did not come within 60 days.
const BOOKS: [&str; 9] = [
    "BASE_URL",
    "BOOKS_TOKEN",
    "BOOKS_URL",
    "CLUSTER",
    "CTL_TOKEN",
    "CTL_URL",
    "MAP_ROOT",
    "SEAL_KEYS",
    "WITHOUT_HYBRID",
];

/// The addresses among them. A function with one of them has to reach it.
const BOOKS_AT: [&str; 2] = ["BOOKS_URL", "CTL_URL"];

/// These are keys, or open something. The file of a site names them and does not hold them.
const SECRET: [&str; 13] = [
    "BOOKS_TOKEN",
    "CASH_KEY",
    "CASH_SECRET",
    "CREDITS_TICKET_KEY",
    "CTL_TOKEN",
    "INBOX_TOKEN",
    "INVITE_KEY",
    "ISSUER_KEYS",
    "OWED_KEY",
    "PAYMENTS_KEY",
    "PROVIDER_KEYS",
    "SEAL_KEYS",
    "SETTLE_KEY",
];

impl Function {
    /// All of them.
    #[must_use]
    pub fn all() -> Vec<Function> {
        let mut all = vec![
            Function::Offers,
            Function::Begin,
            Function::Order,
            Function::Change,
            Function::Tokens,
            Function::Redeem,
            Function::Account,
            Function::Credits,
            Function::Settle,
            Function::Sign,
        ];
        all.extend(Company::ALL.map(Function::Heard));
        all
    }

    /// The function behind `files/server/pay.wasm::` in `code`.
    #[must_use]
    pub fn of_code(code: &str) -> Option<Function> {
        Function::all().into_iter().find(|one| one.code() == code)
    }

    #[must_use]
    pub fn code(self) -> String {
        match self {
            Function::Heard(company) => format!("heard_{}", company.word()),
            Function::Offers => "offers".to_string(),
            Function::Begin => "begin".to_string(),
            Function::Order => "order".to_string(),
            Function::Change => "change".to_string(),
            Function::Tokens => "tokens".to_string(),
            Function::Redeem => "redeem".to_string(),
            Function::Account => "account".to_string(),
            Function::Credits => "credits".to_string(),
            Function::Settle => "settle".to_string(),
            Function::Sign => "sign".to_string(),
        }
    }

    /// The name that a page and a payment company call: `pay.heard.stripe`.
    #[must_use]
    pub fn name(self) -> String {
        format!("pay.{}", self.code().replace('_', "."))
    }

    /// What it does with the payment companies. `None`: it has nothing to do with them, and no key of one.
    #[must_use]
    pub fn part(self) -> Option<Part> {
        match self {
            Function::Offers => Some(Part::Offers),
            Function::Begin | Function::Change | Function::Credits => Some(Part::Orders),
            Function::Settle => Some(Part::Whole),
            Function::Order
            | Function::Tokens
            | Function::Redeem
            | Function::Account
            | Function::Heard(_)
            | Function::Sign => None,
        }
    }

    /// The settings that it has, and it has no others.
    #[must_use]
    pub fn settings(self) -> BTreeSet<&'static str> {
        let (books, more): (bool, &[&str]) = match self {
            Function::Offers => (
                true,
                &[
                    "CASH_MAIL_TO",
                    "ISSUER_KEY_NAMES",
                    "PROVIDERS",
                    "PROVIDER_SETTINGS",
                ],
            ),
            // The key at the payment company is one that can only begin and end an order. It is here, beside the words of a
            // stranger, because who pays may not be written down for a later step.
            Function::Begin | Function::Change => (
                true,
                &[
                    "CASH_KEY",
                    "CASH_MAIL_TO",
                    "ISSUER_KEY_NAMES",
                    "PROVIDERS",
                    "PROVIDER_KEYS",
                    "PROVIDER_SETTINGS",
                ],
            ),
            Function::Order => (true, &["CASH_KEY", "CASH_MAIL_TO"]),
            Function::Tokens => (true, &["ISSUER_KEYS"]),
            Function::Redeem | Function::Account => (true, &["OWED_KEY", "REGIONS"]),
            Function::Credits => (
                true,
                &[
                    "CASH_KEY",
                    "CASH_MAIL_TO",
                    "CREDITS",
                    "CREDITS_TICKET_KEY",
                    "PROVIDERS",
                    "PROVIDER_KEYS",
                    "PROVIDER_SETTINGS",
                ],
            ),
            Function::Heard(_) => (false, &["INBOX_TOKEN", "INBOX_URL", "WITHOUT_HYBRID"]),
            Function::Settle => (
                true,
                &[
                    "CASH_SECRET",
                    "CREDITS",
                    "CREDITS_TICKET_KEY",
                    "INBOX_TOKEN",
                    "INBOX_URL",
                    "OWED_KEY",
                    "PROVIDERS",
                    "PROVIDER_KEYS",
                    "PROVIDER_SETTINGS",
                    "REGIONS",
                    "SETTLE_KEY",
                ],
            ),
            Function::Sign => (false, &["INVITE_KEY", "OWED_KEY", "PAYMENTS_KEY"]),
        };
        let books = books.then_some(BOOKS).into_iter().flatten();
        books.chain(more.iter().copied()).collect()
    }
}

/// What is wrong with the functions in `site`, the `azproxy.json` of a payments site: a sentence for each. An empty list means
/// that every function holds what [`Function::settings`] says, and reaches no host that it has no use for.
#[must_use]
pub fn rules(site: &Value) -> Vec<String> {
    let mut wrong = Vec::new();
    let functions = site["server_functions"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    if functions.is_empty() {
        wrong.push("there is no list server_functions".to_string());
    }
    // The keys at the payment companies of those that sell, and of the one that reads.
    let (mut sells, mut reads) = (BTreeSet::new(), BTreeSet::new());
    // The setting that each secret is used for, and the databases.
    let mut used_for: BTreeMap<String, &str> = BTreeMap::new();
    let (mut books, mut inboxes) = (BTreeSet::new(), BTreeSet::new());
    for entry in functions {
        let name = entry["name"]
            .as_str()
            .unwrap_or("a function without a name");
        let mut say = |what: String| wrong.push(format!("{name}: {what}"));
        let code = entry["code"].as_str().unwrap_or_default();
        let code = code
            .rsplit_once("::")
            .map_or(code, |(_, function)| function);
        let Some(function) = Function::of_code(code) else {
            say(format!("{code} is no function of this program"));
            continue;
        };
        if name != function.name() {
            say(format!("its name is {}", function.name()));
        }
        let env: Vec<(&str, &str)> = texts(&entry["env"]);
        let has: BTreeSet<&str> = env.iter().map(|(name, _)| *name).collect();
        let needs = function.settings();
        for more in has.difference(&needs) {
            say(format!("it has {more}, and does not need it"));
        }
        for missing in needs.difference(&has) {
            say(format!("it lacks {missing}"));
        }
        for (name, value) in &env {
            if BOOKS_AT.contains(name) {
                books.insert(host_of(value).to_string());
            }
            if *name == "INBOX_URL" {
                inboxes.insert(host_of(value).to_string());
            }
            if !SECRET.contains(name) {
                continue;
            }
            if !(value.starts_with("${secret:") && value.ends_with('}')) {
                say(format!("{name} is a secret: write ${{secret:NAME}}"));
                continue;
            }
            match (*name, function) {
                ("PROVIDER_KEYS", Function::Settle) => reads.insert((*value).to_string()),
                ("PROVIDER_KEYS", _) => sells.insert((*value).to_string()),
                _ => true,
            };
            let first = *used_for.entry((*value).to_string()).or_insert(*name);
            if first != *name {
                say(format!(
                    "{value} is the secret for {first}, and {name} needs one of its own"
                ));
            }
        }
        let at = |wanted: &str| env.iter().find(|(name, _)| *name == wanted);
        if let (Some((_, books)), Some((_, ctl))) = (at("BOOKS_URL"), at("CTL_URL")) {
            if books.trim_end_matches('/') != ctl.trim_end_matches('/') {
                say(format!(
                    "BOOKS_URL is {books}, and CTL_URL is {ctl}: write the same address, because the daily backup and azctl read only CTL_URL"
                ));
            }
        }
        for what in reach_of(function, entry, &env) {
            say(what);
        }
        match (function, entry.get("hook")) {
            (Function::Heard(company), Some(headers)) => {
                let headers: Vec<&str> = headers
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect();
                let has =
                    |wanted: &&str| headers.iter().any(|have| have.eq_ignore_ascii_case(wanted));
                if !company.headers().iter().all(has) {
                    say(format!("hook has to name {:?}", company.headers()));
                }
            }
            (Function::Heard(_), None) => say("it is a webhook: write hook".to_string()),
            (_, Some(_)) => say("it is no webhook: remove hook".to_string()),
            (_, None) => {}
        }
    }
    if let Some(both) = sells.intersection(&reads).next() {
        wrong.push(format!(
            "{both} is the key of the functions that sell, and of pay.settle as well: make one at the payment company that can only begin and end an order"
        ));
    }
    if let Some(both) = books.intersection(&inboxes).next() {
        wrong.push(format!(
            "{both} is a database of the books: what strangers send needs one of its own"
        ));
    }
    wrong
}

/// What is wrong with the hosts that `function` may reach.
fn reach_of(function: Function, entry: &Value, env: &[(&str, &str)]) -> Vec<String> {
    let reach: Vec<&str> = entry["reach"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let of = |name: &str| {
        let value = env
            .iter()
            .find(|(have, _)| *have == name)
            .map(|(_, value)| *value)?;
        Some(format!("https://{}", host_of(value)))
    };
    let mut wanted: BTreeSet<String> = BTreeSet::new();
    let settings = function.settings();
    for name in BOOKS_AT.iter().chain(&["INBOX_URL"]) {
        if settings.contains(name) {
            wanted.extend(of(name));
        }
    }
    let mut wrong: Vec<String> = wanted
        .iter()
        .filter(|host| !reach.contains(&host.as_str()))
        .map(|host| format!("reach lacks {host}, which its settings name"))
        .collect();
    let others: Vec<&&str> = reach
        .iter()
        .filter(|host| !wanted.contains(**host))
        .collect();
    match function {
        // These read what strangers send, or hold the key that signs.
        Function::Heard(_) | Function::Sign => {
            wrong.extend(others.iter().map(|host| format!("it may not reach {host}")))
        }
        // These have no business with a payment company.
        Function::Offers
        | Function::Order
        | Function::Tokens
        | Function::Redeem
        | Function::Account => {
            wrong.extend(
                others
                    .iter()
                    .map(|host| format!("it has no use for {host}")),
            );
        }
        Function::Begin | Function::Change | Function::Credits | Function::Settle => {}
    }
    wrong
}

/// `ctl.pay.example` of `libsql://ctl.pay.example/`.
fn host_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    rest.split(['/', '?']).next().unwrap_or(rest)
}

fn texts(table: &Value) -> Vec<(&str, &str)> {
    let table = table.as_object().into_iter().flatten();
    table
        .map(|(name, value)| (name.as_str(), value.as_str().unwrap_or_default()))
        .collect()
}

#[cfg(test)]
#[path = "functions_test.rs"]
mod tests;
