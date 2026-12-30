//! `azctl map key rotate`: the next map key, and a signature of it under everything the operator has signed.
//!
//! The key before it signs for one more day, or ends at once when it was stolen ([`OldKey`]). After that, what is only under its signature counts for nobody who reads it for the
//! first time: a new server takes no map, and a token server that is started again sells nothing. So the rotation signs the newest
//! map of every cluster again, and every price list. So it does with the lists that say where each server finds the databases, and with
//! the words that a payments key or the key of a metadata group has ended. The operator's card then names the new key.
//!
//! A map key is often replaced because it was stolen, and by then the thief may have signed something with it. So a map or a list
//! that was not signed on this computer is shown first ([`super::unread()`]). The rotation signs it only when the person says that it
//! is right; or it leaves such things out, and they end with the old key.
//!
//! A run that is cut off is run again: it goes on with the key that is there already and makes no further one. So does a run on a
//! computer that got the newest key from another one. The plan and the result say it ([`Step::no_new_key`]): whoever wants to replace a
//! stolen key must not think that it is done.

use std::collections::BTreeMap;

use azlin_proto::placement::map::ClusterMap;
use azlin_proto::placement::sign::{map_hash, Issuer, MapKey};
use serde_json::json;

use azinit::util::now;

use super::super::config::confirm;
use super::super::control::Ctl;
use super::super::dbmove::{self, SignedAgain};
use super::super::env::Env;
use super::super::operator_card::{self, Renewed};
use super::super::out::{self, Action};
use super::super::seen::Seen;
use super::super::signed_lists::{self, SignedList};
use super::super::target::{Target, TargetKind, Targets};
use super::keys::{self, key_rotate_with, own_card_checked, own_trust, signing_key, OldKey, Root};
use super::unread::{unread, UnreadMap};
use super::{clusters, found, held, holds, look_by, publish_keeping, same_as_planned, Asked};

/// What the person says about maps and price lists that were not signed on this computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotSignedHere<'a> {
    /// Nothing yet. The rotation shows them and changes nothing.
    Ask,
    /// They are right: he has read them in the plan with this `plan_hash`.
    Read(&'a str),
    /// They stay as they are, and end with the old key.
    LeaveOut,
}

/// The key that everything is signed with in the end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    /// A new one.
    Make { gen: u32 },
    /// The one that is published already, while this computer still signs with an older one. A run here made it and was cut off, or
    /// another computer made it. The keychain has to hold it.
    Take { gen: u32 },
    /// The one that this computer signs with already: the run that made or took it was cut off.
    GoOn { gen: u32 },
}

impl Step {
    const fn gen(self) -> u32 {
        match self {
            Step::Make { gen } | Step::Take { gen } | Step::GoOn { gen } => gen,
        }
    }

    /// The sentence for a run that makes no new key.
    fn no_new_key(self) -> Option<String> {
        match self {
            Step::Make { .. } => None,
            Step::Take { gen } | Step::GoOn { gen } => Some(format!(
                "this makes no new key: g{gen} was there before, from a run that was cut off or from another computer. If g{gen} was stolen, run the command once more when this is done"
            )),
        }
    }
}

/// The newest map of a cluster, under an older key than the one of the [`Step`].
struct OldMap {
    map: ClusterMap,
    /// What is in it that was not signed on this computer.
    unread: Option<UnreadMap>,
}

/// What a rotation finds, before it changes anything.
struct Found {
    step: Step,
    maps: Vec<OldMap>,
    /// The price lists that were signed on this computer.
    lists: Vec<SignedList>,
    /// The ones that were not.
    unread_lists: Vec<SignedList>,
    /// Why the newest map of a cluster does not count: no key can sign such a map again.
    bad_maps: Vec<String>,
    /// The price lists that were not signed here and whose key has ended, a sentence for each.
    ended: Vec<String>,
}

impl Found {
    /// Reads what there is. `issuer`: the root key and its cluster, when this computer has no map key that names them.
    async fn read(ctl: &Ctl, env: &str, issuer: Option<Issuer>) -> anyhow::Result<Found> {
        let trust = match issuer {
            Some(issuer) => keys::trust_from(ctl, &issuer).await?,
            None => own_trust(ctl, env).await?,
        };
        let own = own_card_checked(env)?.map(|card| card.gen);
        let cut_off = ctl.seen.read(Seen::rotation)?;
        let step = match (own, trust.newest()) {
            (Some(own), _) if cut_off == Some(own) => Step::GoOn { gen: own },
            (Some(own), Some(newest)) if newest > own => Step::Take { gen: newest },
            (Some(newest), _) | (None, Some(newest)) => Step::Make {
                gen: newest.saturating_add(1),
            },
            (None, None) => return Err(keys::no_key_of_this_root(issuer.map(|of| of.root))),
        };

        let (mut maps, mut bad_maps) = (Vec::new(), Vec::new());
        for cluster in clusters(ctl).await? {
            let published = look_by(ctl, env, &cluster, issuer).await;
            match published.and_then(|published| found(&cluster, published)) {
                Ok(Some((row, map))) if row.key_gen < step.gen() => {
                    let unread = unread(ctl, env, &map)?;
                    maps.push(OldMap { map, unread });
                }
                Ok(Some(_) | None) => {}
                Err(e) if out::kind_of(&e) == out::REFUSED => {
                    bad_maps.push(format!("the map of cluster {cluster}: {e:#}"));
                }
                Err(e) => return Err(e),
            }
        }

        let (mut lists, mut unread_lists, mut ended) = (Vec::new(), Vec::new(), Vec::new());
        for list in signed_lists::read(ctl, &trust).await? {
            if list.key_gen >= step.gen() {
                continue;
            }
            let own = |seen: &Seen| seen.is_own_list(&list.name(), list.hash());
            if Env::of(env).is_dev() || ctl.seen.read(own)? {
                lists.push(list);
            } else if trust.accepts(list.key_gen, now()) {
                unread_lists.push(list);
            } else {
                ended.push(format!(
                    "{list}: this was not signed on this computer, and its key has ended. It stays as it is"
                ));
            }
        }
        Ok(Found {
            step,
            maps,
            lists,
            unread_lists,
            bad_maps,
            ended,
        })
    }

    /// What the person has to read before it is signed again.
    fn unread_lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        for old in &self.maps {
            if let Some(unread) = &old.unread {
                lines.push(format!("the map of cluster {}:", old.map.cluster));
                lines.extend(unread.lines().iter().map(|line| format!("  {line}")));
            }
        }
        for list in &self.unread_lists {
            lines.push(format!("{list}: this was not signed on this computer"));
        }
        lines
    }

    /// Stands for exactly those maps and lists. Another one that comes in after the person has read them gives another hash.
    fn plan_hash(&self) -> String {
        let unread = self.maps.iter().filter(|old| old.unread.is_some());
        let maps: Vec<String> = unread.map(|old| map_hash(&old.map).to_string()).collect();
        let lists: Vec<(String, &str)> = self
            .unread_lists
            .iter()
            .map(|list| (list.name(), list.hash()))
            .collect();
        blake3::hash(json!([maps, lists]).to_string().as_bytes())
            .to_hex()
            .to_string()
    }

    fn steps(&self, leave_out: bool) -> Vec<String> {
        let mut steps = match self.step {
            Step::Make { gen } => vec![
                format!("make generation {gen}, which the root key vouches for"),
                "keep the old key in this computer's key store, beside the new one".to_string(),
            ],
            Step::Take { gen } => vec![format!(
                "sign with generation {gen} from now on, which is published already"
            )],
            Step::GoOn { gen } => vec![format!(
                "go on with generation {gen}: the run before this one was cut off"
            )],
        };
        for old in &self.maps {
            if old.unread.is_none() || !leave_out {
                steps.push(format!(
                    "sign the map of cluster {} again, as epoch {}",
                    old.map.cluster,
                    old.map.epoch.saturating_add(1)
                ));
            }
        }
        let unread: &[SignedList] = if leave_out {
            &[]
        } else {
            &self.unread_lists[..]
        };
        for list in self.lists.iter().chain(unread) {
            steps.push(format!("sign {} again", list.name()));
        }
        steps.push(
            "sign again where each server finds the databases, and which keys have ended"
                .to_string(),
        );
        steps.push("publish the operator's card with the new key, when there is one".to_string());
        steps
    }
}

/// What has the new signature.
#[derive(Default)]
struct Signed {
    /// The new epoch of each cluster.
    epochs: BTreeMap<String, u64>,
    lists: Vec<String>,
    /// How many servers have the list of their databases under the new key.
    servers: usize,
    warnings: Vec<String>,
}

/// Signs the lists of the databases and the words about ended keys again, in the cluster of `key`. That needs its map, which names the
/// servers. When it has none that counts, the answer says it, and everything else goes on.
async fn sign_words_again(ctl: &Ctl, key: &MapKey, signed: &mut Signed) -> anyhow::Result<()> {
    let cluster = key.issuer().cluster.to_string();
    if !clusters(ctl).await?.contains(&cluster) {
        return Ok(());
    }
    let SignedAgain {
        lists,
        ends,
        orders,
        left,
    } = match dbmove::sign_lists_again(ctl, key).await {
        Ok(again) => again,
        Err(e) if out::kind_of(&e) == out::REFUSED => {
            signed.warnings.push(format!(
                "where the servers of cluster {cluster} find the databases, and which keys have ended, keeps the signature of the old key: {e:#}. `azctl map key rotate` signs it later"
            ));
            return Ok(());
        }
        Err(e) => return Err(e),
    };
    signed.servers = lists;
    signed.warnings.extend(ends.into_iter().map(|end| {
        format!("signed again: {end}. If nobody here has ended it, somebody else had the old map key, and a new key has to take the place of this one")
    }));
    signed.warnings.extend(orders.into_iter().map(|order| {
        format!("signed again: {order}. If nobody here has ordered it, somebody else had the old map key: take the order back")
    }));
    signed.warnings.extend(left);
    Ok(())
}

/// Why `map`, the newest one in the control database, may not be the newest one there is. A new key is made all the same: whoever replaces a
/// stolen one does not wait for the servers.
async fn not_the_newest(ctl: &Ctl, env: &str, map: &ClusterMap) -> anyhow::Result<Option<String>> {
    if Env::of(env).is_dev() {
        return Ok(None);
    }
    let asked = held::ask(ctl, &held::members(map), Some(map)).await?;
    Ok(match asked {
        Asked::NothingNewer => None,
        Asked::Nobody => Some("no server says which map it holds".to_string()),
        Asked::Newer(newer) => Some(format!(
            "{} the newer map {}, so the control database was set back",
            holds(newer.by),
            newer.epoch
        )),
        Asked::Another(other) => Some(format!(
            "{} another map with this number: `{}`",
            holds(other.by),
            keys::SETTLE
        )),
    })
}

/// Signs what was found with `key`. It stops at the first thing that fails: the next run goes on with the rest.
async fn sign_again(
    ctl: &Ctl,
    env: &str,
    key: &MapKey,
    found: &Found,
    leave_out: bool,
) -> anyhow::Result<Signed> {
    let mut signed = Signed::default();
    for old in &found.maps {
        let cluster = &old.map.cluster;
        if old.unread.is_some() && leave_out {
            signed.warnings.push(format!(
                "epoch {} of cluster {cluster} keeps the signature of the old key and ends with it. Correct the map and publish it before that: `azctl map plan --cluster {cluster}`, `azctl map apply --cluster {cluster}`",
                old.map.epoch
            ));
            continue;
        }
        if let Some(why) = not_the_newest(ctl, env, &old.map).await? {
            signed.warnings.push(format!(
                "epoch {} of cluster {cluster} is not signed again, and ends with the old key: {why}. `azctl map key rotate` signs it later, without another new key",
                old.map.epoch
            ));
            continue;
        }
        let row = key
            .sign(&old.map.successor(now()))
            .map_err(|e| out::err(out::REFUSED, e.to_string()))?;
        signed
            .warnings
            .extend(publish_keeping(ctl, env, &row).await?);
        signed.epochs.insert(cluster.clone(), row.epoch);
    }
    let unread: &[SignedList] = if leave_out {
        for list in &found.unread_lists {
            signed.warnings.push(format!(
                "{} keeps the signature of the old key and ends with it. After that it counts for nobody, but it stays in the database and holds its number",
                list.name()
            ));
        }
        &[]
    } else {
        &found.unread_lists[..]
    };
    for list in found.lists.iter().chain(unread) {
        list.sign_again(ctl, key).await?;
        signed.lists.push(list.name());
    }
    sign_words_again(ctl, key, &mut signed).await?;
    // the lists first: the new card lets no list by the old key count
    match operator_card::renew(ctl, env).await? {
        Renewed::NoCard | Renewed::Card { .. } => {}
        Renewed::OtherComputer => signed.warnings.push(
            "whoever adds the operator's card from now on still takes prices by the old key, because this computer has no key to sign a new card with: run `azctl operator-card publish` on the computer that has it".to_string(),
        ),
        Renewed::NotOwn => signed.warnings.push(operator_card::NOT_OWN.to_string()),
    }
    Ok(signed)
}

/// `map key rotate`: the next map key, for which `root` vouches, and its signature under every map and every price list. The plan
/// (`dry_run`) changes nothing and unlocks no key.
///
/// # Errors
/// The root key is needed and not named. There is a map or a price list that was not signed on this computer, and `not_signed_here` does
/// not say what becomes of it; then nothing was changed. The keychain or the database does not answer; when the new key was made
/// already, the next run goes on with it.
pub async fn rotate(
    ctl: &Ctl,
    env: &str,
    root: Root<'_>,
    old_key: OldKey,
    not_signed_here: NotSignedHere<'_>,
    yes: bool,
    dry_run: bool,
) -> anyhow::Result<Action> {
    root.named(env, keys::ROTATE)?;
    // without a map key in the keychain the root key says whose maps are good; it is opened once
    let opened = match (&root, own_card_checked(env)?) {
        (Root::File(file), None) => Some(super::root::open(file)?),
        (Root::Open(_) | Root::NotNamed, _) | (Root::File(_), Some(_)) => None,
    };
    let root = opened.as_ref().map_or(root, Root::Open);
    let known = match root {
        Root::Open(key) => Some(keys::issuer_of(ctl, env, key.id()).await?),
        Root::NotNamed | Root::File(_) => None,
    };
    let found = Found::read(ctl, env, known).await?;
    let gen = found.step.gen();
    let leave_out = not_signed_here == NotSignedHere::LeaveOut;

    let mut a = Action::destructive(
        "map key rotate",
        dry_run,
        format!("replace the cluster-map key of {env} with generation {gen}"),
        Targets::one(Target::own(
            TargetKind::Key,
            format!("the cluster-map key of {env}: generation {gen} takes its place"),
        )),
    );
    a.steps = found.steps(leave_out);
    a.warnings.extend(found.step.no_new_key());
    let old = match old_key {
        OldKey::SignsOneMoreDay => {
            "the servers take the old key for one more day, and then the new one alone"
        }
        OldKey::EndsNow => "the servers refuse the old key as soon as they have the new one",
    };
    a.warnings.push(format!(
        "{old}: copy the new key to every computer that publishes maps"
    ));
    let lines = found.unread_lines();
    a.warnings.extend(lines.iter().cloned());
    a.warnings.extend(found.bad_maps.iter().cloned());
    a.warnings.extend(found.ended.iter().cloned());
    a.details = json!({ "gen": gen, "unread": lines, "plan_hash": found.plan_hash() });
    if dry_run {
        return Ok(a);
    }

    if !found.bad_maps.is_empty() && !leave_out {
        return Err(out::err(
            out::REFUSED,
            format!(
                "nothing was changed. This does not count, and no key can sign it again:\n{}\n`--leave-unread` goes on without it",
                found.bad_maps.join("\n")
            ),
        ));
    }
    match not_signed_here {
        NotSignedHere::Read(hash) => {
            same_as_planned(Some(hash), &found.plan_hash(), "what was not signed here")?;
        }
        NotSignedHere::Ask if yes && !lines.is_empty() => {
            return Err(out::err(
                out::REFUSED,
                format!(
                    "nothing was changed. Nobody has said here that this is right:\n{}\n`--plan-hash {}` says that you have read it, and it gets the new signature. `--leave-unread` signs the rest, and this ends with the old key",
                    lines.join("\n"),
                    found.plan_hash()
                ),
            ));
        }
        NotSignedHere::Ask => {
            for line in &lines {
                say!("{line}");
            }
        }
        NotSignedHere::LeaveOut => {}
    }
    let question =
        format!("replace the map key with generation {gen} and sign everything again with it?");
    if !confirm(&question, yes)? {
        return Err(out::err(out::REFUSED, "cancelled"));
    }

    let key = match found.step {
        Step::Make { .. } | Step::Take { .. } => key_rotate_with(ctl, env, root, old_key).await?,
        Step::GoOn { .. } => signing_key(ctl, env).await?,
    };
    let signed = sign_again(ctl, env, &key, &found, leave_out)
        .await
        .map_err(|e| {
            e.context(format!(
                "map key g{} is there, but not everything has its signature yet. Run the command again: it goes on from here",
                key.gen
            ))
        })?;
    ctl.seen.change(Seen::rotation_ends).await?;
    a.warnings.extend(signed.warnings);
    a.finish(json!({
        "gen": key.gen,
        "new_key": matches!(found.step, Step::Make { .. }),
        "root": key.root(),
        "epochs": signed.epochs,
        "lists": signed.lists,
        "servers": signed.servers,
    }));
    Ok(a)
}

/// What the command prints when it is done: `map key g1 signs now: cluster eu1 at epoch 9, 4 price lists`.
#[must_use]
pub fn rotate_text(a: &Action) -> String {
    let mut signed: Vec<String> = a.result["epochs"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(cluster, epoch)| format!("cluster {cluster} at epoch {epoch}"))
        .collect();
    let lists = a.result["lists"].as_array().map_or(0, Vec::len);
    if lists > 0 {
        signed.push(format!("{lists} price lists"));
    }
    let servers = a.result["servers"].as_u64().unwrap_or_default();
    if servers > 0 {
        signed.push(format!("where {servers} servers find the databases"));
    }
    let what = if signed.is_empty() {
        "there was nothing else to sign".to_string()
    } else {
        signed.join(", ")
    };
    format!("map key g{} signs now: {what}\n", a.result["gen"])
}
