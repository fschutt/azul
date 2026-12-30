//! `azctl map payments-key revoke` and `azctl map group-key revoke`: a key that somebody else may have ends before its day.
//!
//! ```text
//! azctl map payments-key revoke --key 3f7a91c2.. --from 2026-12-28T18:00:00Z
//! ```
//!
//! The time is the first second in which somebody else may have had the key. What the key signed before still counts, and what it signed
//! later counts for nobody. The regular change of a key needs no such word: there the old key ends on the day that the map says.
//!
//! The map key signs the word ([`SignerRevocation`]), it lies in the table `key_ends`, and the leader of the metadata group brings it to
//! every server that votes. The table only carries it. A row of somebody else ends no key, and it does not keep the operator's word out.

use std::fmt;

use azlin_keycert::{Role, SignerId, SignerRevocation};
use azlin_proto::args;
use azlin_proto::placement::address::fingerprint;
use azlin_proto::placement::map::ClusterMap;
use azlin_proto::placement::names;
use azlin_proto::placement::sign::{MapKey, MapTrust, RestoreSigRefusal};
use azlin_proto::time::rfc3339;
use azlin_proto::units::{AnyClock, UnixSecs};
use serde_json::json;

use azinit::util::now;

use super::super::authority::parse_when;
use super::super::config::confirm;
use super::super::control::Ctl;
use super::super::out::{self, Action};
use super::super::target::{Target, TargetKind, Targets};
use super::keys::{own_trust, signing_key};
use super::{published, DEFAULT_CLUSTER};

/// The whole word for a row, and what stood there when it was read: a word that came in between stays.
const PUT: &str = "insert into key_ends (key, text, made_at) values (?, ?, ?) on conflict (key) do update set text = excluded.text, made_at = excluded.made_at where key_ends.text = ?";

/// A key that the map names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Named {
    key: SignerId,
    /// Whose it is.
    of: Owner,
    until: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Owner {
    Payments,
    /// The metadata group with this number.
    Group(u16),
}

impl Owner {
    const fn role(self) -> Role {
        match self {
            Owner::Payments => Role::Payments,
            Owner::Group(_) => Role::Group,
        }
    }
}

impl fmt::Display for Owner {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Owner::Payments => out.write_str("a payments key"),
            Owner::Group(group) => write!(out, "the identity key of metadata group {group}"),
        }
    }
}

/// What the command is about to end.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Ends {
    /// A key that the map names; `last`: the map has no other one that goes on in its place.
    Named { named: Named, last: bool },
    /// A key of the metadata group that the map does not name: one that the identity key certified. It signs the credentials of the
    /// devices.
    Certified,
}

/// What the table says about the key already.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Before {
    /// There is no row.
    NoRow,
    /// The operator's word, and it counts.
    Word(SignerRevocation),
    /// A text that counts for nobody: somebody else wrote it, or the map key that signed it has ended.
    DoesNotCount { text: String, why: String },
}

/// The keys of others that `map` names, the payments keys first.
fn named_keys(map: &ClusterMap) -> Vec<Named> {
    let payments = map.payments.iter().map(|k| Named {
        key: id(&k.key.signer_id()),
        of: Owner::Payments,
        until: k.until,
    });
    let groups = map.groups.iter().map(|k| Named {
        key: id(&k.key.signer_id()),
        of: Owner::Group(k.group),
        until: k.until,
    });
    payments.chain(groups).collect()
}

/// The name of a key as the registry has it: the same 48 bytes.
fn id(name: &names::SignerId) -> SignerId {
    SignerId::from_bytes(*name.bytes())
}

/// The 96 digits of `key`.
fn digits(key: &SignerId) -> String {
    azlin_proto::hex(key.as_bytes())
}

/// Which key the person means with `text`, and what ends with it.
///
/// # Errors
/// It is no name of a key. Or the map says something else about it: a payments key that it does not name is a slip, and the stolen key would
/// go on; and a key of the other kind has another command.
fn which(map: &ClusterMap, role: Role, text: &str) -> anyhow::Result<(SignerId, Ends)> {
    let refused = |why: String| out::err(out::REFUSED, why);
    let key = names::SignerId::parse(text.trim()).map_err(|e| {
        out::err(
            out::USAGE,
            format!("--key: {e}. {}", what_the_map_names(map, role)),
        )
    })?;
    let key = id(&key);
    let all = named_keys(map);
    match all.iter().find(|named| named.key == key) {
        Some(named) if named.of.role() == role => {
            let goes_on =
                |other: &&Named| other.of == named.of && other.key != key && other.until.is_none();
            let last = !all.iter().any(|other| goes_on(&other));
            Ok((
                key,
                Ends::Named {
                    named: *named,
                    last,
                },
            ))
        }
        Some(named) => Err(refused(format!(
            "this is {}: `azctl map {} revoke` ends it",
            named.of,
            word_of(named.of.role())
        ))),
        None => match role {
            Role::Group => Ok((key, Ends::Certified)),
            Role::Payments => Err(refused(format!(
                "the map names no payments key {text}. {}",
                what_the_map_names(map, role)
            ))),
        },
    }
}

/// The keys of `role` in the map, each with its whole name.
fn what_the_map_names(map: &ClusterMap, role: Role) -> String {
    let lines: Vec<String> = named_keys(map)
        .iter()
        .filter(|named| named.of.role() == role)
        .map(|named| {
            let ends = named
                .until
                .map_or(String::new(), |until| format!(", until {}", rfc3339(until)));
            format!("\n  {} ({}{ends})", digits(&named.key), named.of)
        })
        .collect();
    if lines.is_empty() {
        format!("The map names no {role} key.")
    } else {
        format!("The map names:{}", lines.concat())
    }
}

/// The word of the command line for the keys of `role`.
const fn word_of(role: Role) -> &'static str {
    match role {
        Role::Payments => "payments-key",
        Role::Group => "group-key",
    }
}

/// The first second from which the key ends. A day alone is its first second, so what a thief signed at any hour of it counts for nobody.
///
/// # Errors
/// It is no time, or one that is still to come.
fn from_when(text: &str, now: i64) -> anyhow::Result<UnixSecs<AnyClock>> {
    let text = text.trim();
    let day = text.len() == 10 && text.contains('-');
    let first_second = if day {
        format!("{text}T00:00:00Z")
    } else {
        text.to_string()
    };
    let from = parse_when(&first_second).ok_or_else(|| {
        out::err(
            out::USAGE,
            format!("--from: {text:?} is no time: write a day (2026-12-28), a time (2026-12-28T18:00:00Z) or unix seconds"),
        )
    })?;
    if from > now {
        return Err(out::err(
            out::REFUSED,
            format!(
                "--from: {} is still to come. Name the first second in which somebody else may have had the key",
                rfc3339(from)
            ),
        ));
    }
    Ok(UnixSecs::new(from))
}

/// The word that the table has for `key`, checked.
async fn word_before(
    ctl: &Ctl,
    trust: &MapTrust,
    key: &SignerId,
    now: i64,
) -> anyhow::Result<Before> {
    let sql = "select text from key_ends where key = ?";
    let found = ctl.client.query(sql, args![digits(key)]).await?;
    let Some(row) = found.iter().next() else {
        return Ok(Before::NoRow);
    };
    let text = row.text("text")?;
    let word = match SignerRevocation::parse(&text) {
        Ok(word) => word,
        Err(e) => {
            return Ok(Before::DoesNotCount {
                text,
                why: e.to_string(),
            })
        }
    };
    if word.key != *key {
        let why = "it is about another key".to_string();
        return Ok(Before::DoesNotCount { text, why });
    }
    Ok(match word.check(trust, now) {
        Ok(()) => Before::Word(word),
        Err(e) => Before::DoesNotCount {
            text,
            why: e.to_string(),
        },
    })
}

/// The ends of the payments keys that `map` names, as the operator has signed them. A paper that such a key signed since then counts for
/// nobody.
///
/// # Errors
/// The table cannot be read, or it has a word about one of these keys that does not count. Then nobody knows here whether the key has
/// ended, so nothing may be signed that goes by it.
pub async fn ended_payments(
    ctl: &Ctl,
    env: &str,
    map: &ClusterMap,
) -> anyhow::Result<Vec<SignerRevocation>> {
    let trust = own_trust(ctl, env).await?;
    let mut ended = Vec::new();
    for named in &map.payments {
        let key = id(&named.key.signer_id());
        let doubt = match word_before(ctl, &trust, &key, now()).await? {
            Before::NoRow => continue,
            Before::Word(word) => match word.role {
                Role::Payments => {
                    ended.push(word);
                    continue;
                }
                Role::Group => "it ends a key of a metadata group".to_string(),
            },
            Before::DoesNotCount { why, .. } => why,
        };
        return Err(out::err(
            out::REFUSED,
            format!(
                "the database has a word about the payments key {} that does not count ({doubt}). If somebody else may have had this key, `azctl map payments-key revoke` ends it again. If not, somebody has written into the table key_ends: find out who, and then delete the row",
                digits(&key)
            ),
        ));
    }
    Ok(ended)
}

/// The words that got a new signature, and those that did not, a sentence for each.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EndsAgain {
    pub signed: Vec<String>,
    pub left: Vec<String>,
}

/// Signs every word about an ended key again with `by`, the map key that takes the place of the one before. A word counts for as long as
/// the map key that signed it, so without this a stolen payments key would be good again a day after the next map key begins.
///
/// The map key directly before `by` may have been stolen, and then the thief may have ended a key that is good. That is found out quickly
/// and a new key helps, while a stolen key that goes on is not seen at all. So his word is signed again as well, and the answer names
/// every word for the person to read.
///
/// A word of an older map key counted for nobody before today, and it stays so. *Example:* map key 0 was stolen a year ago. Its thief
/// writes into the table today that the payments key has ended. When map key 2 takes the place of key 1, this word goes into
/// [`EndsAgain::left`].
///
/// A row that is no word of the operator goes there too. *Example:* somebody has changed one letter in the word about a key that was
/// stolen. Now the word counts for nobody, and the person has to say it again.
///
/// # Errors
/// The database does not answer. What was signed stays, and another run signs the rest.
pub async fn sign_ends_again(
    ctl: &Ctl,
    trust: &MapTrust,
    by: &MapKey,
) -> anyhow::Result<EndsAgain> {
    let sql =
        "select rowid as at, key, text from key_ends where rowid > ? order by rowid limit 100";
    let mut again = EndsAgain::default();
    let mut no_words = Vec::new();
    let mut at = i64::MIN;
    let gens = trust.trusted().iter().map(|pin| pin.gen);
    let before = gens.filter(|gen| *gen < by.gen).max();
    loop {
        let page = ctl.client.query(sql, args![at]).await?;
        if page.is_empty() {
            again.left.extend(say_no_words(&no_words));
            return Ok(again);
        }
        for row in page.iter() {
            at = row.int("at")?;
            // azctl writes texts; another value there is somebody else's
            let (key, text) = (row.str("key"), row.str("text"));
            let word = SignerRevocation::parse(&text).ok();
            let Some(word) = word.filter(|word| digits(&word.key) == key) else {
                no_words.push(key);
                continue;
            };
            let (role, since) = (word.role, rfc3339(word.from.get()));
            let named = format!("the {role} key {key}, which has ended since {since}");
            match word.check(trust, now()) {
                // a run before has signed it already
                Ok(()) if word.voucher == by.public().map_key_id() => continue,
                Ok(()) => {}
                Err(RestoreSigRefusal::RetiredKey { key_gen }) if Some(key_gen) == before => {}
                Err(RestoreSigRefusal::RetiredKey { key_gen }) => {
                    again.left.push(format!(
                        "{named}: signed by map key {key_gen}, which had ended before. If it is right, `azctl map {} revoke` says it again",
                        word_of(role)
                    ));
                    continue;
                }
                Err(
                    RestoreSigRefusal::UnknownKey { .. }
                    | RestoreSigRefusal::NotItsUse { .. }
                    | RestoreSigRefusal::BadSignature { .. },
                ) => {
                    no_words.push(key);
                    continue;
                }
            }
            let new = SignerRevocation::issue(word.role, word.key, word.from, by)
                .map_err(|e| e.to_string())
                .and_then(|new| match new.check(trust, now()) {
                    Ok(()) => Ok(new),
                    Err(e) => Err(e.to_string()),
                });
            match new {
                Ok(new) => {
                    let put = args![key.as_str(), new.to_text(), now(), text];
                    if ctl.client.execute(PUT, put).await? == 0 {
                        let why = "somebody else has just written about this key";
                        again.left.push(format!("{named}: {why}"));
                    } else {
                        again.signed.push(named);
                    }
                }
                Err(why) => again.left.push(format!("{named}: {why}")),
            }
        }
    }
}

/// So many rows that are no word of the operator are named. Whoever writes into the table can write any number of them.
const NAMED: usize = 20;

/// The sentences about the rows for `keys`, which are no word of the operator.
fn say_no_words(keys: &[String]) -> Vec<String> {
    let is_a_key = |key: &&String| {
        key.len() == 2 * SignerId::LEN && key.bytes().all(|b| b.is_ascii_hexdigit())
    };
    // the name of any other row is a text that somebody chose for the person to read
    let mut said: Vec<String> = keys
        .iter()
        .filter(is_a_key)
        .take(NAMED)
        .map(|key| {
            format!(
                "the row about the key {key} in key_ends is no word of the operator, or somebody has changed it: it ends no key. If this key has ended, `azctl map payments-key revoke` or `azctl map group-key revoke` says it again"
            )
        })
        .collect();
    match keys.len().saturating_sub(said.len()) {
        0 => {}
        more => said.push(format!(
            "{more} more rows in key_ends are no word of the operator"
        )),
    }
    said
}

/// What the end of the only identity key of a metadata group means for its people.
const NOBODY_SIGNS_IN: &str = "Until the map names a new key, nobody can sign in to this group.";

/// The question before the word is signed. A program with `--json` gets the question alone, so it has the worst of it too.
fn question(ends: &Ends, what: &str) -> String {
    match ends {
        Ends::Named { named, last: true } => match named.of {
            Owner::Group(_) => format!("{NOBODY_SIGNS_IN} {what}?"),
            Owner::Payments => format!("{what}?"),
        },
        Ends::Named { last: false, .. } | Ends::Certified => format!("{what}?"),
    }
}

/// What stops working, a sentence for each.
fn what_stops(ends: &Ends, role: Role, from: &str) -> Vec<String> {
    let mut stops = vec![match role {
        Role::Payments => format!(
            "what this key signed since {from} counts for nobody. An account keeps the plan it has until the payments service sends its papers since then again, signed with another key"
        ),
        Role::Group => format!(
            "what this key signed since {from} counts for nobody, and neither do the keys that it certified since then: the devices that signed in with one of these sign in again"
        ),
    }];
    match ends {
        Ends::Named { named, last } => {
            if let Some(until) = named.until {
                stops.push(format!(
                    "the map already says that this key signs until {}: it now ends earlier",
                    rfc3339(until)
                ));
            }
            if *last {
                stops.push(match role {
                    Role::Payments => "the map names no other payments key: nobody can raise his plan until it does. The payments service makes a new key, and `azctl map payments-key set --file FILE` puts it into the map".to_string(),
                    Role::Group => format!("{NOBODY_SIGNS_IN} This word ends the key at once, so have the map with the new key ready before you go on"),
                });
            }
        }
        Ends::Certified => stops.push(
            "the map does not name this key, so it can only be one that the identity key certified. Compare all 96 digits: a slip ends no key, and the stolen one goes on"
                .to_string(),
        ),
    }
    stops
}

/// What the person says about the key.
#[derive(clap::Args, Debug, Clone)]
pub struct EndedKey {
    /// The name of the key: all 96 digits.
    #[arg(long)]
    pub key: String,
    /// The first second in which somebody else may have had it: 2026-12-28, 2026-12-28T18:00:00Z or unix seconds.
    #[arg(long)]
    pub from: String,
    #[arg(long, default_value = DEFAULT_CLUSTER)]
    pub cluster: String,
    #[arg(long)]
    pub dry_run: bool,
}

/// `azctl map payments-key revoke` and `azctl map group-key revoke`: the operator's word that a key has ended. The plan (`dry_run`)
/// changes nothing and unlocks no key.
///
/// # Errors
/// There is no such key, or the time is still to come. The keychain or the database does not answer, or the map key may not sign orders.
pub async fn revoke_key(
    ctl: &Ctl,
    env: &str,
    role: Role,
    ended: &EndedKey,
    yes: bool,
) -> anyhow::Result<Action> {
    let EndedKey {
        key,
        from,
        cluster,
        dry_run,
    } = ended;
    let dry_run = *dry_run;
    let refused = |why: String| out::err(out::REFUSED, why);
    let Some((_, map)) = published(ctl, env, cluster).await? else {
        return Err(refused(format!("cluster {cluster} has no map yet")));
    };
    let from = from_when(from, now())?;
    let (key, ends) = which(&map, role, key)?;
    let trust = own_trust(ctl, env).await?;
    let before = word_before(ctl, &trust, &key, now()).await?;

    let (name, since) = (digits(&key), rfc3339(from.get()));
    let code = fingerprint(&name);
    let whose = match &ends {
        Ends::Named { named, .. } => named.of.to_string(),
        Ends::Certified => "a key that the metadata group signs credentials with".to_string(),
    };
    let mut a = Action::destructive(
        &format!("map {} revoke", word_of(role)),
        dry_run,
        format!("{code} signs nothing that counts since {since}"),
        Targets::one(Target::own(
            TargetKind::Key,
            format!("{whose} of cluster {cluster}: {name}"),
        )),
    );
    a.steps = vec![
        format!("sign with the map key of {env} that {code} has ended"),
        "the leader of the metadata group takes the word to every server that votes".to_string(),
    ];
    a.warnings = what_stops(&ends, role, &since);
    a.details = json!({ "role": role.as_str(), "key": name, "code": code, "from": from.get() });
    let stood = match before {
        Before::NoRow => None,
        Before::Word(word) if word.role == role && word.from.get() <= from.get() => {
            a.steps.clear();
            a.warnings = vec![format!(
                "this key has ended already, since {}",
                rfc3339(word.from.get())
            )];
            a.finish(json!({ "key": name, "from": word.from.get(), "new": false }));
            return Ok(a);
        }
        Before::Word(word) => Some(word.to_text()),
        Before::DoesNotCount { text, why } => {
            a.warnings.push(format!(
                "the database has a word about this key that does not count ({why}). The new one takes its place"
            ));
            Some(text)
        }
    };
    if dry_run {
        return Ok(a);
    }
    if !yes {
        for line in &a.warnings {
            say!("{line}");
        }
    }
    let what = format!("End {whose} ({code}) since {since}");
    if !confirm(&question(&ends, &what), yes)? {
        return Err(refused("cancelled".to_string()));
    }

    let by = signing_key(ctl, env).await?;
    let word = SignerRevocation::issue(role, key, from, &by).map_err(|e| refused(e.to_string()))?;
    // read again: `signing_key` may just have put the row of the key back
    word.check(&own_trust(ctl, env).await?, now()).map_err(|e| {
        refused(format!(
            "nobody would believe this word: {e}. `azctl map key rotate --root-file FILE` makes a map key that may sign orders"
        ))
    })?;
    let put = args![
        name.as_str(),
        word.to_text(),
        now(),
        stood.unwrap_or_default()
    ];
    if ctl.client.execute(PUT, put).await? == 0 {
        return Err(refused(
            "somebody else has just written about this key. Run the command again: it shows what stands there".to_string(),
        ));
    }
    a.finish(json!({ "key": name, "from": from.get(), "new": true }));
    Ok(a)
}

/// What the command prints when it is done.
#[must_use]
pub fn revoke_text(a: &Action) -> String {
    let key = a.details["code"].as_str().unwrap_or_default();
    let since = rfc3339(a.result["from"].as_i64().unwrap_or_default());
    if a.result["new"].as_bool().unwrap_or_default() {
        format!("{key} has ended, since {since}. The servers that vote take it within a minute\n")
    } else {
        format!("{key} had ended before, since {since}\n")
    }
}

#[cfg(test)]
#[path = "end_key_tests.rs"]
mod tests;
