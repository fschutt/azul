//! Storage operators other than Azlin on the command line: `azdrive cloud operator` (short: `azdrive operator`), and
//! the way of every other cloud command to the token server of its drive.
//!
//! The way is chosen by the drive itself: its token in the secrets file names its operator, and the operator's
//! confirmed card names the address ([`azcloud_kit::operators`]). No switch, no variable and no file of the user can
//! send it elsewhere; a drive whose operator is not on this computer stops with the question for the card.

use std::io::Read;

use anyhow::{anyhow, bail, Context, Result};
use azcloud_kit::{
    account::{Account, AccountFile, JoinCode},
    azlin_contract::Cents,
    drive::TransportFactory,
    endpoints::offered_test_cluster,
    operators::{fetch_card, link_trust, split, test_cluster},
    settings::Settings,
    state::StateDir,
    TokenServer,
};
use azul_appkit_config::operators::{
    fingerprint, Adding, Operator, OperatorLink, LINK_PREFIX, MAX_CARD_BYTES, TEST_CLUSTER,
};
use serde_json::{json, Value};

use super::{account::open_state, args::Args, Net, Output};

/// Where the requests of one drive go: the token server, the transports of its calls and of its bucket.
pub(super) struct Way {
    pub(super) token_url: String,
    pub(super) transports: TransportFactory,
    pub(super) operator: Option<Operator>,
}

impl Way {
    /// Azlin's own: the token server of this run.
    fn azlin(settings: &Settings, net: &Net) -> Result<Way> {
        Ok(Way {
            token_url: settings.token_url()?.to_string(),
            transports: net.transports.clone(),
            operator: None,
        })
    }

    fn of(operator: Operator, net: &Net) -> Way {
        Way {
            token_url: operator.token_server().to_string(),
            transports: (net.of_operator)(operator.trust()),
            operator: Some(operator),
        }
    }

    /// The operator as a line of the text: nothing for Azlin.
    pub(super) fn line(&self) -> String {
        self.operator.as_ref().map_or_else(String::new, |operator| {
            format!("storage operator: {}\n", said(operator))
        })
    }

    /// The operator in the JSON answer; `null` for Azlin.
    pub(super) fn json(&self) -> Value {
        self.operator.as_ref().map_or(Value::Null, json_of)
    }
}

/// The way of the drive `drive` (else the current one) of `state`.
///
/// # Errors
///
/// The drive's operator is not on this computer, or its card is not the confirmed one.
pub(super) fn way_of_drive(
    settings: &Settings,
    net: &Net,
    state: &StateDir,
    drive: Option<&str>,
) -> Result<Way> {
    match Account::operator_of(state, drive)? {
        Some(id) => Ok(Way::of(state.operators().get(&id)?, net)),
        None => Way::azlin(settings, net),
    }
}

/// The way of a join code: its token names the operator of the drive.
pub(super) fn way_of_code(
    settings: &Settings,
    net: &Net,
    state: &StateDir,
    code: &JoinCode,
) -> Result<Way> {
    let Some(id) = split(&code.drive_token)?.0 else {
        return Way::azlin(settings, net);
    };
    match state.operators().get(id) {
        Ok(operator) => Ok(Way::of(operator, net)),
        Err(why) => {
            let host = code
                .token_url
                .split_once("://")
                .map_or("", |(_, host)| host);
            let link = OperatorLink::read(&format!("{LINK_PREFIX}{host}#{id}"));
            // The link asks the server for its card; the id in it is the one the token names, so a wrong address in the
            // code brings no other operator.
            let hint = link.map_or_else(
                |_| String::new(),
                |link| format!("\nazdrive operator add '{}'", link.text()),
            );
            Err(anyhow!("{why}{hint}"))
        }
    }
}

/// The way of a sign-up: `--operator` names one of this computer.
pub(super) fn way_of_signup(
    settings: &Settings,
    net: &Net,
    state: &StateDir,
    args: &Args,
) -> Result<Way> {
    match args.value("--operator") {
        Some(words) => Ok(Way::of(state.operators().find(words)?, net)),
        None => Way::azlin(settings, net),
    }
}

fn mark(test: bool) -> &'static str {
    if test {
        "TEST "
    } else {
        ""
    }
}

fn said(operator: &Operator) -> String {
    format!(
        "{}{} ({}, {})",
        mark(operator.is_test()),
        operator.name(),
        operator.token_server(),
        operator.fingerprint()
    )
}

fn json_of(operator: &Operator) -> Value {
    json!({
        "name": operator.name(), "id": operator.id(), "fingerprint": operator.fingerprint(),
        "token_server": operator.token_server(), "hosts": operator.trust().hosts(), "contact": operator.contact(),
        "serial": operator.serial(), "test": operator.is_test(), "link": operator.link(),
    })
}

/// The card as the person compares it.
fn shown(operator: &Operator) -> String {
    let mut text = format!(
        "{}{}\n  fingerprint  {}\n  address      {}\n",
        mark(operator.is_test()),
        operator.name(),
        operator.fingerprint(),
        operator.token_server()
    );
    let hosts: Vec<&str> = operator
        .trust()
        .hosts()
        .iter()
        .map(String::as_str)
        .collect();
    if !hosts.is_empty() {
        text.push_str(&format!("  hosts        {}\n", hosts.join(", ")));
    }
    if !operator.contact().is_empty() {
        text.push_str(&format!("  contact      {}\n", operator.contact()));
    }
    text.push_str(&format!("  card         number {}\n", operator.serial()));
    text
}

/// The drives of this computer that are of the operator `id`, by name.
fn drives_of(state: &StateDir, id: &str) -> Result<Vec<String>> {
    let file = AccountFile::load(&state.account_file())?;
    let mut names = Vec::new();
    for record in &file.drives {
        if Account::operator_of(state, Some(&record.id))?.as_deref() == Some(id) {
            names.push(format!("{} ({})", record.name, record.id));
        }
    }
    Ok(names)
}

/// Reads at most one card's length from `from`.
fn read_card(from: impl Read, what: &str) -> Result<String> {
    let mut text = String::new();
    from.take(MAX_CARD_BYTES as u64 + 1)
        .read_to_string(&mut text)
        .with_context(|| what.to_string())?;
    Ok(text)
}

/// The card the person names: a link, a file, `-` for standard input.
fn offered(net: &Net, what: &str) -> Result<Operator> {
    if what.starts_with(LINK_PREFIX) {
        let link = OperatorLink::read(what)?;
        let transport = (net.of_operator)(&link_trust(&link)?)();
        return Ok(fetch_card(&link, transport.as_ref())?);
    }
    let text = if what == "-" {
        read_card(std::io::stdin().lock(), "standard input")?
    } else {
        read_card(
            std::fs::File::open(what).with_context(|| what.to_string())?,
            what,
        )?
    };
    // A file may hold the link as well: what a QR code reader writes down.
    if text.trim_start().starts_with(LINK_PREFIX) {
        return offered(net, text.trim());
    }
    Ok(Operator::read(&text)?)
}

fn add(state: &StateDir, net: &Net, args: &Args) -> Result<Output> {
    let what = args
        .rest()
        .get(1)
        .ok_or_else(|| anyhow!("azdrive operator add <card file | link | -> [--yes]"))?;
    let operator = offered(net, what)?;
    let store = state.operators();
    let adding = store.judge(&operator)?;
    let mut value = json!({"ok": true, "operator": json_of(&operator), "added": false});
    let mut text = shown(&operator);
    if adding == Adding::Same {
        text.push_str("this card is on this computer already\n");
        return Ok((value, text));
    }
    if !args.on("--yes") {
        value["ok"] = json!(false);
        text.push_str(match adding {
            Adding::Newer => "a newer card of an operator you have: compare the address, then run again with --yes\n",
            _ => "compare the fingerprint with the one the operator tells you, then run again with --yes\n",
        });
        return Ok((value, text));
    }
    store.add(&operator)?;
    value["added"] = json!(true);
    text.push_str("added\n");
    Ok((value, text))
}

fn list(state: &StateDir) -> Result<Output> {
    let operators = state.operators().list()?;
    let mut rows = vec![json!({"name": "Azlin", "built_in": true})];
    let mut text = String::from("Azlin (built in)\n");
    for listed in &operators {
        match &listed.card {
            Some(card) => {
                rows.push(json_of(card));
                text.push_str(&format!("{}\n", said(card)));
            }
            None => {
                rows.push(json!({"name": listed.pin.name, "id": listed.pin.id, "test": listed.pin.test, "card": "missing"}));
                text.push_str(&format!(
                    "{} ({}): its card is missing or was changed, add it again\n",
                    listed.pin.name,
                    fingerprint(&listed.pin.id)
                ));
            }
        }
    }
    Ok((json!({"ok": true, "operators": rows}), text))
}

/// The id of the operator on this computer that `words` mean, also when its card is gone.
fn known(state: &StateDir, words: &str) -> Result<(String, String)> {
    let listed = state.operators().list()?;
    let mut found = listed.iter().filter(|l| {
        l.pin.id == words
            || fingerprint(&l.pin.id).eq_ignore_ascii_case(words)
            || l.pin.name.eq_ignore_ascii_case(words)
            || (words == "test" && l.pin.test)
    });
    match (found.next(), found.next()) {
        (Some(one), None) => Ok((one.pin.id.clone(), one.pin.name.clone())),
        (None, _) => bail!("no storage operator \"{words}\" is on this computer (azdrive operator list)"),
        _ => bail!("\"{words}\" is more than one storage operator: say its fingerprint (azdrive operator list)"),
    }
}

fn remove(state: &StateDir, args: &Args) -> Result<Output> {
    let words = args
        .rest()
        .get(1)
        .ok_or_else(|| anyhow!("azdrive operator remove <name | fingerprint | test> [--yes]"))?;
    let (id, name) = known(state, words)?;
    let drives = drives_of(state, &id)?;
    if !drives.is_empty() && !args.on("--yes") {
        bail!(
            "{name} has drives on this computer: {}. They stop until its card is added again. Run again with --yes",
            drives.join(", ")
        );
    }
    state.operators().remove(&id)?;
    let value = json!({"ok": true, "removed": {"name": name, "id": id}, "drives": drives});
    Ok((value, format!("removed {name}\n")))
}

/// The test cluster of this computer as an operator: one command, no card to pass around.
fn use_test_cluster(settings: &Settings, state: &StateDir, args: &Args) -> Result<Output> {
    let address = match args.rest().get(1) {
        Some(address) => address.clone(),
        None => offered_test_cluster(&settings.config),
    };
    // Made before the one it replaces goes: an address that is refused changes nothing.
    let operator = test_cluster(&address)?;
    let store = state.operators();
    // One test cluster at a time: another address takes the place of the one before, and only of that one.
    if let Some(before) = store
        .list()?
        .into_iter()
        .find(|l| l.pin.test && l.pin.name == TEST_CLUSTER)
    {
        let same = before
            .card
            .as_ref()
            .is_some_and(|card| card.token_server() == address.trim_end_matches('/'));
        if same {
            let text = "the test cluster is on this computer already\n";
            return Ok((
                json!({"ok": true, "added": false, "operator": before.card.as_ref().map(json_of)}),
                text.into(),
            ));
        }
        let drives = drives_of(state, &before.pin.id)?;
        if !drives.is_empty() && !args.on("--yes") {
            bail!(
                "the test cluster before has drives here: {}. Run again with --yes",
                drives.join(", ")
            );
        }
        store.remove(&before.pin.id)?;
    }
    store.add(&operator)?;
    let text = format!(
        "{}added. Sign up with: azdrive cloud signup --operator \"{TEST_CLUSTER}\"\nSwitch it off with: azdrive operator remove test\n",
        shown(&operator)
    );
    Ok((
        json!({"ok": true, "added": true, "operator": json_of(&operator)}),
        text,
    ))
}

/// `1.99 EUR`, with the decimals the currency has.
fn amount(cents: &Cents) -> String {
    let digits = cents.currency.minor_digits();
    let unit = 10_u64.pow(digits);
    let code = cents.currency.as_str();
    if digits == 0 {
        return format!("{} {code}", cents.amount);
    }
    let width = usize::try_from(digits).unwrap_or(2);
    format!(
        "{}.{:0width$} {code}",
        cents.amount / unit,
        cents.amount % unit
    )
}

/// The prices the operator has signed: the list is refused whole when a price is not the signed one.
fn prices(state: &StateDir, net: &Net, args: &Args) -> Result<Output> {
    let words = args
        .rest()
        .get(1)
        .ok_or_else(|| anyhow!("azdrive operator prices <name | fingerprint>"))?;
    let way = Way::of(state.operators().find(words)?, net);
    let transport = (way.transports)();
    let tiers = TokenServer::new(&way.token_url, transport.as_ref())?
        .with_signers(state.signers())
        .tiers()?;
    let test = way.operator.as_ref().is_some_and(Operator::is_test);
    let money = |cents: Option<&Cents>| cents.map_or_else(|| String::from("-"), amount);
    let mut text = way.line();
    let mut rows = Vec::new();
    for tier in &tiers.tiers {
        let (month, year) = (money(tier.price(false)), money(tier.price(true)));
        text.push_str(&format!(
            "{:<8} {month:>14} a month {year:>14} a year\n",
            tier.quota_text()
        ));
        rows.push(
            json!({"id": tier.id, "quota_bytes": tier.quota_bytes, "month": month, "year": year}),
        );
    }
    if test {
        text.push_str("TEST: nothing is paid, and these prices are signed by nobody\n");
    }
    Ok((
        json!({"ok": true, "operator": way.json(), "signed": !test, "tiers": rows}),
        text,
    ))
}

/// `azdrive cloud operator <what>`.
pub(super) fn cmd_operator(settings: &Settings, net: &Net, args: &Args) -> Result<Output> {
    let state = open_state(settings, args)?;
    match args.rest().first().map(String::as_str) {
        Some("add") => add(&state, net, args),
        None | Some("list") => list(&state),
        Some("remove") => remove(&state, args),
        Some("test") => use_test_cluster(settings, &state, args),
        Some("prices") => prices(&state, net, args),
        Some(other) => bail!("operator {other}: add, list, remove, test or prices"),
    }
}

#[cfg(test)]
#[path = "operator_test.rs"]
mod operator_test;
