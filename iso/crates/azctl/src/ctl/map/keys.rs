//! The map key on the operator's computer: how it is made and replaced, and which map keys this computer believes.
//!
//! The root key of the cluster vouches for every map key ([`super::root`]). The entry of the map key in the keychain names that
//! root and the cluster, and from these two names alone azctl knows whose maps are good. An environment has one map key, so its control
//! database is that of one cluster; a second cluster of the operator is another environment, also under the same root key. The rows of the table `map_keys` bring the newer keys and are
//! checked against it: whoever writes there can add a row, and no row of his counts.

use azlin_proto::args;
use azlin_proto::placement::names::{ClusterName, MapKeyId, RootId};
use azlin_proto::placement::prices::PriceAnchor;
use azlin_proto::placement::rows;
use azlin_proto::placement::sign::{
    key_trust, Issuer, KeyRow, MapKey, MapKeyCard, MapTrust, RootKey, Uses,
};
use serde::Serialize;

use azinit::util::now;

use super::super::config::secret_name;
use super::super::control::Ctl;
use super::super::env::Env;
use super::super::keychain;
use super::super::out;
use super::super::seen::Seen;
use super::root::{self, RootFile};

/// Where a step finds the root key when it needs it.
#[derive(Debug, Clone, Copy)]
pub enum Root<'a> {
    /// The person named none. The local cluster has its own; a step for another one stops and says how to name it.
    NotNamed,
    /// In a file, sealed with a passphrase.
    File(&'a RootFile),
    /// Opened already.
    Open(&'a RootKey),
}

impl<'a> Root<'a> {
    /// The file that the person named, if one was.
    #[must_use]
    pub const fn of(file: Option<&'a RootFile>) -> Root<'a> {
        match file {
            Some(file) => Root::File(file),
            None => Root::NotNamed,
        }
    }

    /// Whether a step for `env` that needs the root key can look for it: a plan says so before anything is confirmed.
    ///
    /// # Errors
    /// The person named none, and `env` is not the local cluster. The answer names `command`.
    pub fn named(&self, env: &str, command: &str) -> anyhow::Result<()> {
        match self {
            Root::Open(_) | Root::File(_) => Ok(()),
            Root::NotNamed if Env::of(env).is_dev() => Ok(()),
            Root::NotNamed => Err(not_named(env, command)),
        }
    }

    /// The root key that is there.
    pub(super) fn open(&self, env: &str) -> anyhow::Result<RootKey> {
        match self {
            Root::Open(key) => Ok((*key).clone()),
            Root::File(file) => root::open(file),
            Root::NotNamed if Env::of(env).is_dev() => root::of_local_cluster(env),
            Root::NotNamed => Err(not_named(env, ROTATE)),
        }
    }

    /// The root key for a new cluster: made when there is none.
    fn found(&self, env: &str) -> anyhow::Result<RootKey> {
        match self {
            Root::Open(key) => Ok((*key).clone()),
            Root::File(file) => root::make_or_open(file).map(|at_hand| at_hand.key().clone()),
            Root::NotNamed if Env::of(env).is_dev() => root::of_local_cluster(env),
            Root::NotNamed => Err(not_named(env, INIT)),
        }
    }
}

/// The commands that take the file of the root key.
pub const INIT: &str = "azctl map key init --root-file FILE";
pub const ROTATE: &str = "azctl map key rotate --root-file FILE";
pub const SETTLE: &str = "azctl map settle --root-file FILE";

fn not_named(env: &str, command: &str) -> anyhow::Error {
    out::err(
        out::NOT_CONFIGURED,
        format!(
            "this needs the root key of {env}, which lies in a file sealed with a passphrase and not on this computer: `{command}`. Keep the file on a stick or in a safe; whoever has it and the passphrase decides which maps the servers take"
        ),
    )
}

/// The rows of the table `map_keys`, unchecked: [`own_trust`] says which of them count.
pub async fn key_rows(ctl: &Ctl) -> anyhow::Result<Vec<KeyRow>> {
    let r = ctl
        .client
        // gate:rows-of-servers allow: the root key's name comes from the keychain, and only the rows that the root signed count
        .query("select * from map_keys order by gen", vec![])
        .await?;
    Ok(r.iter().filter_map(rows::key_row).collect())
}

/// The map keys whose signature counts for azctl: those that the cluster's root key vouches for. The name of the root stands in
/// this computer's keychain.
///
/// It never comes out of the table `map_keys`. Whoever can write that table put his own key in front, signed a map of the cluster
/// in which server 3 was his computer, and azctl built the next map on it.
///
/// This computer remembers the keys it has seen. So whoever deletes the row of generation 2 does not bring generation 1 back.
///
/// # Errors
/// The keychain has no map key or could not be read, or the database does not answer: whose maps are good is not known then.
pub async fn own_trust(ctl: &Ctl, env: &str) -> anyhow::Result<MapTrust> {
    trust_from(ctl, &own_issuer(env)?).await
}

/// [`own_trust`] for a root key and a cluster that are known in another way: the person has just opened the root key ([`issuer_of`]).
pub(super) async fn trust_from(ctl: &Ctl, issuer: &Issuer) -> anyhow::Result<MapTrust> {
    let offered = key_rows(ctl).await?;
    let held = ctl.seen.read(Seen::map_keys)?;
    let trust = key_trust(Some(issuer), &held, &offered);
    remember(ctl, trust.rows()).await?;
    Ok(trust)
}

pub(super) async fn remember(ctl: &Ctl, rows: &[KeyRow]) -> anyhow::Result<()> {
    ctl.seen.change(|seen| seen.keep_map_keys(rows)).await
}

/// The cluster in which `root`, a root key that the person has opened, vouches for the map keys of `env`. The map key of this computer
/// says it. Without one it is the cluster of the first row that this root key has signed.
///
/// # Errors
/// It has signed none: it is the file of another cluster. Or the keychain or the database does not answer.
pub(super) async fn issuer_of(ctl: &Ctl, env: &str, root: RootId) -> anyhow::Result<Issuer> {
    if let Some(card) = own_card_checked(env)?.filter(|card| card.issuer.root == root) {
        return Ok(card.issuer);
    }
    let mut rows = ctl.seen.read(Seen::map_keys)?;
    rows.extend(key_rows(ctl).await?);
    let signed = |issuer: &Issuer| {
        issuer.root == root && !key_trust(Some(issuer), &[], &rows).trusted().is_empty()
    };
    let mut claimed = rows.iter().filter_map(KeyRow::claimed_issuer);
    claimed
        .find(signed)
        .ok_or_else(|| no_key_of_this_root(Some(root)))
}

/// The cluster's root key and the name of the cluster, from the open half of the map key in this keychain: nobody is asked for a
/// fingerprint.
///
/// # Errors
/// The keychain has no map key, or could not be read.
pub fn own_issuer(env: &str) -> anyhow::Result<Issuer> {
    own_card_checked(env)?.map(|card| card.issuer).ok_or_else(|| {
        out::err(
            out::NOT_CONFIGURED,
            format!(
                "this computer's keychain has no map key of {env}, so whether a map of the cluster or a price list is ours cannot be checked: copy `{}` from the keychain of the computer that made it. A new cluster gets one with `azctl map key init`",
                key_name(env)
            ),
        )
    })
}

/// The open half of the operator's map key, read without unlocking it; none when this keychain has no map key.
///
/// # Errors
/// The keychain could not be read, or what it has is no map key.
pub fn own_card_checked(env: &str) -> anyhow::Result<Option<MapKeyCard>> {
    let unread = |why: String| keychain::not_read("the map key", &why);
    match keychain::public_checked(&key_name(env)).map_err(unread)? {
        Some(card) => MapKeyCard::parse(&card)
            .map(Some)
            .map_err(|e| unread(e.to_string())),
        None => Ok(None),
    }
}

pub(super) fn key_name(env: &str) -> String {
    secret_name(env, "map-key")
}

/// Where a rotation keeps the map key of generation `gen` beside the current one.
pub(super) fn kept_key_name(env: &str, gen: u32) -> String {
    secret_name(env, &format!("map-key-g{gen}"))
}

/// What `map key show` says: the map key of this computer and the ones that count beside it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct KeyDoc {
    pub gen: u32,
    /// What the servers get as `[map] root` in node.toml.
    pub root: RootId,
    /// The one cluster that the key signs for.
    pub cluster: ClusterName,
    /// The name of the key: what two people compare instead of its 3,500 characters.
    pub key: MapKeyId,
    /// Who signs the prices, as an operator's card and a build of the apps name him ([`price_anchor`]).
    pub prices: Option<String>,
    pub generations: Vec<Generation>,
    /// Rows of the table that count for nobody, and why.
    pub refused: Vec<String>,
}

/// A map key that the root key vouches for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Generation {
    pub gen: u32,
    pub key: MapKeyId,
    /// What the root key lets it sign.
    pub signs: String,
    pub counts: Counts,
}

/// Whether what a map key signed counts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Counts {
    /// It is the newest.
    Current,
    /// There is a newer one, and this one counts up to that second.
    Until(i64),
}

/// What an app has to know beforehand to believe a price: the root key, the cluster, and the newest map key as the lowest one that
/// counts. A rotation signs every price list again, so no list needs an older key. An app that begins with this line takes no price by
/// an earlier key, whoever has it.
#[must_use]
pub fn price_anchor(trust: &MapTrust) -> Option<PriceAnchor> {
    Some(PriceAnchor {
        issuer: *trust.issuer()?,
        lowest: trust.newest()?,
    })
}

#[must_use]
pub fn key_doc(own: &MapKeyCard, trust: &MapTrust) -> KeyDoc {
    KeyDoc {
        gen: own.gen,
        root: own.issuer.root,
        cluster: own.issuer.cluster,
        key: own.key,
        prices: price_anchor(trust).map(|anchor| anchor.to_string()),
        generations: trust
            .trusted()
            .iter()
            .map(|pin| Generation {
                gen: pin.gen,
                key: pin.key.map_key_id(),
                signs: pin.uses.to_string(),
                counts: trust
                    .retires_at(pin.gen)
                    .map_or(Counts::Current, Counts::Until),
            })
            .collect(),
        refused: trust
            .refused()
            .iter()
            .map(|r| format!("generation {}: {}", r.gen, r.why))
            .collect(),
    }
}

#[must_use]
pub fn key_text(doc: &KeyDoc) -> String {
    let mut text = format!(
        "map key g{} {} of cluster {}\nnode.toml: [map] root = \"{}\"\n",
        doc.gen, doc.key, doc.cluster, doc.root
    );
    if let Some(prices) = &doc.prices {
        text.push_str(&format!("prices are signed by: {prices}\n"));
    }
    for g in &doc.generations {
        let counts = match g.counts {
            Counts::Current => "signs now".to_string(),
            Counts::Until(end) => format!("counts until {}", azlin_proto::time::rfc3339(end)),
        };
        text.push_str(&format!("  g{} {}: {counts} ({})\n", g.gen, g.key, g.signs));
    }
    for why in &doc.refused {
        text.push_str(&format!("  does not count: {why}\n"));
    }
    text
}

/// [`own_card_checked`] for a display: none when there is none and when it does not read.
#[must_use]
pub fn own_card(env: &str) -> Option<MapKeyCard> {
    keychain::public(&key_name(env)).and_then(|card| MapKeyCard::parse(&card).ok())
}

/// The operator's current map key from the keychain (unlocked to sign), as a three-way answer: a
/// key store that could not be read, or an entry that is no map key, is [`keychain::Read::Failed`]
/// and never "no key" (X-DELTA-OPS-CMD-25: `map key init` made a second key where the read failed).
#[must_use]
pub fn map_key_read(env: &str) -> keychain::Read<MapKey> {
    match keychain::read(&key_name(env)) {
        keychain::Read::Found(s) => match MapKey::from_entry(&s) {
            Ok(k) => keychain::Read::Found(k),
            Err(e) => keychain::Read::Failed(format!("{}: {e}", key_name(env))),
        },
        keychain::Read::Absent => keychain::Read::Absent,
        keychain::Read::Failed(why) => keychain::Read::Failed(why),
    }
}

/// The operator's current map key from the keychain, none when it holds none or could not be read:
/// for a display that degrades to "no key". A step that signs reads [`signing_key`].
#[must_use]
pub fn map_key(env: &str) -> Option<MapKey> {
    match map_key_read(env) {
        keychain::Read::Found(k) => Some(k),
        keychain::Read::Absent | keychain::Read::Failed(_) => None,
    }
}

/// The map key for a step that signs, with its row in the table `map_keys`, so that everybody who reads what it signs can check
/// it. The local cluster gets one here when it has none.
///
/// # Errors
/// There is no key, the keychain could not be read, or the key's row is not there and cannot be put there.
pub async fn signing_key(ctl: &Ctl, env: &str) -> anyhow::Result<MapKey> {
    match map_key_read(env) {
        keychain::Read::Found(key) => {
            row_in_place(ctl, env, &key, Root::NotNamed).await?;
            Ok(key)
        }
        keychain::Read::Absent if Env::of(env).is_dev() => Ok(key_init(ctl, env).await?.0),
        keychain::Read::Absent => Err(out::err(
            out::NOT_CONFIGURED,
            "no map key in this keychain: `azctl map key init` (or copy it from the machine that has it)",
        )),
        keychain::Read::Failed(why) => Err(keychain::not_read("the map key", &why)),
    }
}

/// [`key_init_with`] for a person who named no root key, and for the local cluster, which has its own.
///
/// # Errors
/// As [`key_init_with`].
pub async fn key_init(ctl: &Ctl, env: &str) -> anyhow::Result<(MapKey, bool)> {
    key_init_with(ctl, env, Root::NotNamed).await
}

/// [`key_init_for`] with the name that a cluster has when nobody gives it another one.
///
/// # Errors
/// As [`key_init_for`].
pub async fn key_init_with(ctl: &Ctl, env: &str, root: Root<'_>) -> anyhow::Result<(MapKey, bool)> {
    key_init_for(ctl, env, super::DEFAULT_CLUSTER, root).await
}

/// `map key init`: the root key of a new cluster, its first map key (generation 0) in the keychain, and the root's word for it in
/// the table `map_keys`. The key signs for `cluster` alone. A map key that is there is kept, and its row is put back when it is missing.
/// Whether the key is new.
///
/// # Errors
/// `cluster` is no name of a cluster, or this computer's map key signs for another one. The root key is needed and not named, the keychain does not read or does not take the key, the table has the keys of a cluster
/// that this computer does not know, or the database does not answer.
pub async fn key_init_for(
    ctl: &Ctl,
    env: &str,
    cluster: &str,
    root: Root<'_>,
) -> anyhow::Result<(MapKey, bool)> {
    let cluster = ClusterName::parse(cluster).map_err(|e| out::err(out::USAGE, e.to_string()))?;
    let rows = key_rows(ctl).await?;
    // a key is made only where the keychain says it holds none: one that did not read stops here,
    // and the `Absent` of this read is the licence `create` writes through (a key another azctl
    // made since is refused there, never written over: X-DELTA-STRUCT-KIT-8)
    let none = match keychain::seen(&key_name(env), "the map key")? {
        keychain::Seen::Found(entry, _) => {
            // an entry that is no map key is no absent one: it is kept as it is
            let key = MapKey::from_entry(&entry).map_err(|e| {
                keychain::not_read("the map key", &format!("{}: {e}", key_name(env)))
            })?;
            of_cluster(key.issuer(), env, cluster.as_str())?;
            row_in_place(ctl, env, &key, root).await?;
            return Ok((key, false));
        }
        keychain::Seen::Absent(none) => none,
    };
    if let Some(r) = rows.first() {
        return Err(out::err(
            out::REFUSED,
            format!(
                "map_keys has generation {} already, but this keychain has no map key: copy `{}` from the machine that made it. If no computer has it any more, `azctl map key rotate --root-file FILE` makes the next one",
                r.gen,
                key_name(env)
            ),
        ));
    }
    let root = root.found(env)?;
    let issuer = Issuer {
        root: root.id(),
        cluster,
    };
    let key = MapKey::generate(0, issuer)?;
    let row = root.vouch(&key, Uses::ALL, 0, now())?;
    keychain::create(none, &key_name(env), &key.entry())
        .map_err(|e| anyhow::anyhow!("the keychain did not take the map key: {e}"))?;
    remember(ctl, std::slice::from_ref(&row)).await?;
    insert_key_row(ctl, &row).await?;
    Ok((key, true))
}

/// Whether the map key of `env` signs for `cluster`.
///
/// # Errors
/// It is the key of another cluster.
pub fn of_cluster(own: Issuer, env: &str, cluster: &str) -> anyhow::Result<()> {
    if own.cluster.as_str() == cluster {
        return Ok(());
    }
    Err(out::err(
        out::REFUSED,
        format!(
            "the map key of {env} signs for the cluster {} and for no other one, so nothing is signed for {cluster}. A second cluster gets an environment of its own, with its own control database; it can have the same root key",
            own.cluster
        ),
    ))
}

/// Sees to it that the table has the row of `key`: the one this computer kept, else the root's word once more.
async fn row_in_place(ctl: &Ctl, env: &str, key: &MapKey, root: Root<'_>) -> anyhow::Result<()> {
    let card = key.card();
    let rows = key_rows(ctl).await?;
    let good = key_trust(Some(&card.issuer), &[], &rows);
    if good.rows().iter().any(|r| r.is_of(&card)) {
        return remember(ctl, good.rows()).await;
    }
    if rows.iter().any(|r| r.gen == card.gen) {
        return Err(out::err(
            out::REFUSED,
            format!(
                "the row of generation {} in map_keys is not the one that the root key signed for this computer's map key: somebody changed it, or the keychain has the map key of another cluster. Nothing is signed with the key before that row is gone",
                card.gen
            ),
        ));
    }
    let held = ctl.seen.read(Seen::map_keys)?;
    let kept = key_trust(Some(&card.issuer), &held, &[]);
    let row = match kept.rows().iter().find(|r| r.is_of(&card)) {
        Some(row) => row.clone(),
        None => {
            let root = root.open(env)?;
            same_root(&root, card.issuer.root)?;
            // nobody knows here any more whether the generations before were stolen, so none of them signs beside this one
            root.vouch(key, Uses::ALL, card.gen, now())?
        }
    };
    remember(ctl, std::slice::from_ref(&row)).await?;
    insert_key_row(ctl, &row).await
}

fn same_root(at_hand: &RootKey, wanted: RootId) -> anyhow::Result<()> {
    if at_hand.id() == wanted {
        return Ok(());
    }
    Err(out::err(
        out::REFUSED,
        format!(
            "this is root key {}, and the cluster's is {wanted}: it is the file of another cluster",
            at_hand.id()
        ),
    ))
}

pub(super) async fn insert_key_row(ctl: &Ctl, r: &KeyRow) -> anyhow::Result<()> {
    ctl.client
        .execute(
            "insert into map_keys (gen, cluster, uses, lowest, pubkey, vouch, activated_at, created_at) values (?, ?, ?, ?, ?, ?, ?, ?)",
            args![
                r.gen,
                r.cluster.as_str(),
                r.uses.as_str(),
                r.lowest,
                r.pubkey.as_str(),
                r.vouch.as_str(),
                r.activated_at,
                now()
            ],
        )
        .await?;
    Ok(())
}

/// What becomes of the map key that is replaced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OldKey {
    /// It signs for one more day, so everybody has time to get the next one.
    SignsOneMoreDay,
    /// Somebody else has it, or may have it. The root's word for the next key ends it at once, for everybody who has that word, whatever
    /// his clock says.
    EndsNow,
}

impl OldKey {
    /// The lowest generation that still signs beside the one after `newest`.
    const fn lowest(self, newest: u32) -> u32 {
        match self {
            OldKey::SignsOneMoreDay => newest,
            OldKey::EndsNow => newest.saturating_add(1),
        }
    }
}

/// `map key rotate`: the next generation of the map key, which the root key vouches for, becomes the keychain's key. The one
/// before stays as `<env>/map-key-g<N>`, and `old_key` says how long it signs. The caller ([`super::rotate()`]) signs everything again with the
/// new one.
///
/// It is the way out of two troubles. The map key was stolen: the root key names the next one, which a stolen map key cannot do.
/// The map key was lost: the keychain has none, and the root key names the next one after the newest of the table.
///
/// The new key is kept as `<env>/map-key-g<N+1>` before its row is published (K3-5). Published
/// first, a run cut off before the keychain write left nodes trusting a generation whose
/// private half existed nowhere; once the old one retired (24 h) no map could be signed, and
/// the re-run collided on the row. A run cut off after the publish is finished by the next
/// one: the row of N+1 is there and the kept key is its key. The same when another computer made
/// N+1 and the operator has copied its entry `<env>/map-key-g<N+1>` here.
///
/// This computer remembers that a rotation has begun ([`Seen::rotation_begins`]) only when it has the key in hand, right before it
/// takes it as its own. A run that found no key leaves nothing behind. Else the next rotation would take a key for its own that was
/// made elsewhere and copied here later, and would make no new one, although that key may be the stolen one.
///
/// # Errors
/// The root key is needed and not named, or is the one of another cluster; the newest generation is one whose key is on another
/// computer; the keychain or the database does not answer.
pub async fn key_rotate_with(
    ctl: &Ctl,
    env: &str,
    root: Root<'_>,
    old_key: OldKey,
) -> anyhow::Result<MapKey> {
    let old = match map_key_read(env) {
        keychain::Read::Found(key) => Some(key),
        keychain::Read::Absent => None,
        keychain::Read::Failed(why) => return Err(keychain::not_read("the map key", &why)),
    };
    let keep = |name: &str, k: &MapKey| -> anyhow::Result<()> {
        keychain::put(name, &format!("the map key `{name}`"), &k.entry()).map(|_| ())
    };
    let next = match &old {
        Some(old) => {
            let trust = trust_from(ctl, &old.issuer()).await?;
            match trust.trusted().last().filter(|newest| newest.gen > old.gen) {
                // no further key is made: the published one is in this keychain, or this ends here
                Some(newest) => {
                    let next = kept_key(env, newest.gen, &newest.key.map_key_id())?;
                    keep(&kept_key_name(env, old.gen), old)?;
                    next
                }
                None => {
                    // asked for before anything is changed
                    let root = root.open(env)?;
                    same_root(&root, old.root())?;
                    keep(&kept_key_name(env, old.gen), old)?;
                    next_key(ctl, env, &root, old.issuer(), (old.gen, old_key), keep).await?
                }
            }
        }
        None => {
            if let Root::NotNamed = root {
                return Err(out::err(
                    out::NOT_CONFIGURED,
                    "no map key in this keychain: `azctl map key init` makes the first one of a cluster. If the cluster has one and no computer holds it any more, `azctl map key rotate --root-file FILE` makes the next one",
                ));
            }
            let root = root.open(env)?;
            let issuer = issuer_of(ctl, env, root.id()).await?;
            let trust = trust_from(ctl, &issuer).await?;
            let Some(newest) = trust.newest() else {
                return Err(no_key_of_this_root(Some(root.id())));
            };
            next_key(ctl, env, &root, issuer, (newest, old_key), keep).await?
        }
    };
    ctl.seen
        .change(|seen| seen.rotation_begins(next.gen))
        .await?;
    keep(&key_name(env), &next)?;
    Ok(next)
}

/// No map key is there that the next one could follow.
pub(super) fn no_key_of_this_root(root: Option<RootId>) -> anyhow::Error {
    let root = root.map_or("this root key".to_string(), |root| {
        format!("root key {root}")
    });
    out::err(
        out::REFUSED,
        format!(
            "{root} vouches for none of the keys in map_keys: it is the file of another cluster, or this cluster has no map key yet (`azctl map key init`)"
        ),
    )
}

/// The generation after `newest`, for the cluster of `issuer`, kept in the keychain first and then published.
async fn next_key(
    ctl: &Ctl,
    env: &str,
    root: &RootKey,
    issuer: Issuer,
    (newest, old_key): (u32, OldKey),
    keep: impl Fn(&str, &MapKey) -> anyhow::Result<()>,
) -> anyhow::Result<MapKey> {
    let gen = newest.saturating_add(1);
    let next = MapKey::generate(gen, issuer)?;
    let row = root.vouch(&next, Uses::ALL, old_key.lowest(newest), now())?;
    keep(&kept_key_name(env, gen), &next)?;
    insert_key_row(ctl, &row).await?;
    remember(ctl, std::slice::from_ref(&row)).await?;
    Ok(next)
}

/// The key of the published generation `gen`, which an earlier run kept in this keychain.
fn kept_key(env: &str, gen: u32, published: &MapKeyId) -> anyhow::Result<MapKey> {
    let name = kept_key_name(env, gen);
    let held = match keychain::read(&name) {
        keychain::Read::Found(entry) => MapKey::from_entry(&entry)
            .ok()
            .filter(|k| k.gen == gen && k.card().key == *published),
        keychain::Read::Absent => None,
        keychain::Read::Failed(why) => {
            return Err(keychain::not_read(&format!("the map key `{name}`"), &why))
        }
    };
    held.ok_or_else(|| {
        out::err(
            out::REFUSED,
            format!(
                "map_keys has generation {gen} already, but this keychain does not hold its key (`{name}`): copy it from the machine that rotated"
            ),
        )
    })
}
