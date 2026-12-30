//! The bytes of the order that brings a signed map and the map keys.
//!
//! The map stands in it as the operator signed it. Whoever changes one letter has a map without a
//! signature.

use azlin_cluster_map::keys::KeyRow;
use azlin_cluster_map::sign::{MapRow, MAX_BODY};

use crate::canon::{Canon, Reader, Writer};
use crate::cluster_rows::{get_stamp, put_stamp};
use crate::dispatch::map::{MapCmd, MapRefused, MapReply, SentMap};
use crate::error::CanonError;

/// The most bytes of a name, of a hash and of the list of what a key may sign.
const WORD_MOST: usize = 256;
/// The most bytes of a public key in base64. One of today has 3,500.
const KEY_MOST: usize = 16 * 1024;
/// The most bytes of the signatures of a map and of the root key. The word of the root key about a
/// dispute can have 64 KB, two signatures of a map key have 13 KB.
const SIGNATURES_MOST: usize = 128 * 1024;

variants_in_bytes! { MapCmd {
    1 => First { issuer, map },
    2 => Next(map),
    3 => Keys(keys),
} }

fields_in_bytes! { SentMap { row, keys } }

variants_in_bytes! { MapReply {
    1 => Taken,
    2 => Settled,
    3 => Same,
    4 => Refused(why),
    5 => KeysTaken,
} }

variants_in_bytes! { MapRefused {
    1 => NoRootKey,
    2 => HasARootKey,
    3 => NotSigned,
    4 => OtherCluster,
    5 => ReplacedKey,
    6 => Older,
    7 => AnotherWithThisNumber,
    8 => NoWordOfTheRoot,
    9 => TakesBack,
    10 => Unreadable,
    11 => NoPaymentsKey,
    12 => NoVoters,
    13 => TooManyKeys,
    14 => AnotherKeyWithThisNumber,
} }

fn text(r: &mut Reader<'_>, most: usize) -> Result<String, CanonError> {
    r.text(most).map(str::to_owned)
}

impl Canon for MapRow {
    fn put(&self, w: &mut Writer) {
        let MapRow {
            cluster,
            epoch,
            body,
            hash,
            key_gen,
            sig,
            created_at,
        } = self;
        w.blob(cluster.as_bytes());
        w.u64(*epoch);
        w.blob(body.as_bytes());
        w.blob(hash.as_bytes());
        w.u32(*key_gen);
        w.blob(sig.as_bytes());
        put_stamp(*created_at, w);
    }

    fn get(r: &mut Reader<'_>) -> Result<MapRow, CanonError> {
        Ok(MapRow {
            cluster: text(r, WORD_MOST)?,
            epoch: r.u64()?,
            body: text(r, MAX_BODY)?,
            hash: text(r, WORD_MOST)?,
            key_gen: r.u32()?,
            sig: text(r, SIGNATURES_MOST)?,
            created_at: get_stamp(r)?,
        })
    }
}

impl Canon for KeyRow {
    fn put(&self, w: &mut Writer) {
        let KeyRow {
            gen,
            cluster,
            uses,
            lowest,
            pubkey,
            vouch,
            activated_at,
        } = self;
        w.u32(*gen);
        w.blob(cluster.as_bytes());
        w.blob(uses.as_bytes());
        w.u32(*lowest);
        w.blob(pubkey.as_bytes());
        w.blob(vouch.as_bytes());
        put_stamp(*activated_at, w);
    }

    fn get(r: &mut Reader<'_>) -> Result<KeyRow, CanonError> {
        Ok(KeyRow {
            gen: r.u32()?,
            cluster: text(r, WORD_MOST)?,
            uses: text(r, WORD_MOST)?,
            lowest: r.u32()?,
            pubkey: text(r, KEY_MOST)?,
            vouch: text(r, SIGNATURES_MOST)?,
            activated_at: get_stamp(r)?,
        })
    }
}
