//! An engine without cryptography, for tests: keys, messages and signatures are JSON records that keep
//! the rules of [`crate::engine`], so everything around an engine can be tested without one. Anyone can
//! open what it "encrypts". It is compiled into the tests of this crate and into nothing else.

use std::collections::BTreeSet;

use azul_crypto::{
    aead::{aead_open, aead_seal, AeadAlg},
    hash::sha384,
    limits::Limits as CryptoLimits,
    Rng,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::{Deserialize, Serialize};

use crate::{
    address,
    engine::{
        Algorithm, Cert, Certs, Detached, Engine, Fingerprint, Found, Issuer, KeyId, NewKey, Opened, Recipients, RevocationReason, SecretKey, Status,
    },
    error::Error,
    limits::Limits,
    secret::{SecretBytes, SecretText},
};

/// The engine.
#[derive(Debug, Default, Clone, Copy)]
pub struct FakeEngine;

/// The first byte of every record: binary data, as OpenPGP's packets are.
const MARK: u8 = 0xff;

#[derive(Clone, Serialize, Deserialize)]
struct KeyRecord {
    key: String,
    created: i64,
    stamp: i64,
    expires: Option<i64>,
    revoked: bool,
    user_ids: Vec<String>,
    /// `None`: a public key. `Some("")`: an open secret one. Else the hash of its passphrase.
    secret: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct MessageRecord {
    ids: Vec<String>,
    #[serde(default)]
    hidden: Vec<String>,
    protected: bool,
    sealed: String,
}

#[derive(Serialize, Deserialize)]
struct Inside {
    text: String,
    signatures: Vec<SignatureRecord>,
}

#[derive(Clone, Serialize, Deserialize)]
struct SignatureRecord {
    by: String,
    over: String,
    made: i64,
    hash: String,
}

fn digest(data: &[u8]) -> String {
    sha384(data).iter().map(|b| format!("{b:02x}")).collect()
}

fn write<T: Serialize>(record: &T) -> Vec<u8> {
    let mut out = vec![MARK];
    out.extend(serde_json::to_vec(record).unwrap_or_default());
    out.push(b'\n');
    out
}

fn read<T: for<'a> Deserialize<'a>>(data: &[u8]) -> Result<Vec<T>, Error> {
    let records: Vec<T> = data
        .split(|b| *b == b'\n')
        .filter(|line| !line.is_empty())
        .map(|line| line.strip_prefix(&[MARK]).and_then(|json| serde_json::from_slice(json).ok()))
        .collect::<Option<_>>()
        .ok_or(Error::Malformed("fake"))?;
    if records.is_empty() {
        return Err(Error::Malformed("fake"));
    }
    Ok(records)
}

fn encryption_id(fingerprint: &Fingerprint) -> KeyId {
    KeyId(fingerprint.bytes().first_chunk::<8>().copied().unwrap_or_default())
}

fn cert_of(record: &KeyRecord) -> Result<Cert, Error> {
    let fingerprint = Fingerprint::parse(&record.key).ok_or(Error::Malformed("fake"))?;
    let public = KeyRecord { secret: None, ..record.clone() };
    Ok(Cert {
        data: write(&public),
        encryption_ids: vec![encryption_id(&fingerprint)],
        signing_ids: vec![fingerprint.key_id()],
        fingerprint,
        algorithm: Algorithm::Curve25519,
        created: record.created,
        expires: record.expires,
        revoked: record.revoked,
        user_ids: record.user_ids.clone(),
    })
}

fn secret_of(record: &KeyRecord) -> Result<SecretKey, Error> {
    Ok(SecretKey { cert: cert_of(record)?, secret: SecretBytes::new(write(&KeyRecord { secret: Some(String::new()), ..record.clone() })) })
}

fn record_of(key: &SecretKey) -> Result<KeyRecord, Error> {
    read::<KeyRecord>(key.secret.expose())?.pop().ok_or(Error::Malformed("fake"))
}

fn made_by(key: &SecretKey, data: &[u8], now: i64) -> SignatureRecord {
    SignatureRecord { by: key.cert.fingerprint.hex(), over: digest(data), made: now, hash: String::from("SHA512") }
}

fn judge(record: &SignatureRecord, data: &[u8], certs: &dyn Certs) -> Result<Found, Error> {
    let fingerprint = Fingerprint::parse(&record.by).ok_or(Error::Malformed("fake"))?;
    let status = match certs.with_id(fingerprint.key_id()).into_iter().find(|c| c.fingerprint == fingerprint) {
        _ if matches!(record.hash.as_str(), "MD5" | "SHA1" | "RIPEMD160") => Status::WeakHash,
        None => Status::UnknownKey,
        Some(_) if record.over != digest(data) => Status::Bad,
        Some(cert) if cert.revoked => Status::Revoked(cert),
        Some(cert) if cert.expires.is_some_and(|at| at <= record.made) => Status::Expired(cert),
        Some(cert) => Status::Good(cert),
    };
    Ok(Found { issuer: Issuer { id: Some(fingerprint.key_id()), fingerprint: Some(fingerprint) }, status, made: record.made })
}

fn box_key() -> [u8; 32] {
    sha384(b"a fake key that everybody knows").first_chunk::<32>().copied().unwrap_or_default()
}

impl FakeEngine {
    /// A key for `user_id`, made at 1000, that never expires; `seed` makes it another one.
    #[must_use]
    pub fn key(seed: u8, user_id: &str) -> SecretKey {
        let record = KeyRecord {
            key: format!("{seed:02x}").repeat(20),
            created: 1000,
            stamp: 1000,
            expires: None,
            revoked: false,
            user_ids: user_id.split('\n').map(str::to_string).collect(),
            secret: Some(String::new()),
        };
        secret_of(&record).unwrap_or_else(|why| unreachable!("{why}"))
    }

    /// The message without its integrity protection.
    #[must_use]
    pub fn without_integrity(message: &[u8]) -> Vec<u8> {
        let mut record = read::<MessageRecord>(message).ok().and_then(|mut all| all.pop()).unwrap_or_else(|| unreachable!());
        record.protected = false;
        write(&record)
    }

    /// The signature as if it were made over `hash`.
    #[must_use]
    pub fn over_hash(signature: &[u8], hash: &str) -> Vec<u8> {
        let mut record = read::<SignatureRecord>(signature).ok().and_then(|mut all| all.pop()).unwrap_or_else(|| unreachable!());
        record.hash = hash.to_string();
        write(&record)
    }

    /// The message with all its recipients hidden.
    #[must_use]
    pub fn with_hidden_recipients(message: &[u8]) -> Vec<u8> {
        let mut record = read::<MessageRecord>(message).ok().and_then(|mut all| all.pop()).unwrap_or_else(|| unreachable!());
        record.hidden.append(&mut record.ids);
        write(&record)
    }
}

impl Engine for FakeEngine {
    fn create(&self, key: &NewKey, rng: &mut dyn Rng) -> Result<SecretKey, Error> {
        address::of_user_id(&key.user_id).ok_or(Error::Refused("user-id"))?;
        let mut bytes = [0u8; 20];
        rng.fill(&mut bytes)?;
        let fingerprint = Fingerprint::new(&bytes).ok_or(Error::Rng)?;
        secret_of(&KeyRecord {
            key: fingerprint.hex(),
            created: key.created,
            stamp: key.created,
            expires: key.expires,
            revoked: false,
            user_ids: vec![key.user_id.clone()],
            secret: Some(String::new()),
        })
    }

    fn public_keys(&self, data: &[u8], limits: &Limits) -> Result<Vec<Cert>, Error> {
        crate::error::cap("cert", data.len(), limits.key_file)?;
        read::<KeyRecord>(data)?.iter().map(cert_of).collect()
    }

    fn secret_keys(&self, data: &[u8], passphrase: Option<&SecretText>, _: &Limits) -> Result<Vec<SecretKey>, Error> {
        read::<KeyRecord>(data)?
            .iter()
            .map(|record| match &record.secret {
                None => Err(Error::Malformed("no-secret-key")),
                Some(lock) if !lock.is_empty() && passphrase.is_none_or(|p| p.with(|text| digest(text.as_bytes())) != *lock) => Err(Error::WrongPassphrase),
                Some(_) => secret_of(record),
            })
            .collect()
    }

    fn lock(&self, key: &SecretKey, passphrase: &SecretText, _: &mut dyn Rng) -> Result<Vec<u8>, Error> {
        Ok(write(&KeyRecord { secret: Some(passphrase.with(|text| digest(text.as_bytes()))), ..record_of(key)? }))
    }

    fn set_expiry(&self, key: &SecretKey, expires: Option<i64>, now: i64, _: &mut dyn Rng) -> Result<SecretKey, Error> {
        if expires.is_some_and(|at| at <= key.cert.created) {
            return Err(Error::Refused("expiry"));
        }
        secret_of(&KeyRecord { expires, stamp: now, ..record_of(key)? })
    }

    fn revoke(&self, key: &SecretKey, _: RevocationReason, now: i64, _: &mut dyn Rng) -> Result<SecretKey, Error> {
        secret_of(&KeyRecord { revoked: true, stamp: now, ..record_of(key)? })
    }

    fn merge(&self, one: &Cert, other: &Cert, _: &Limits) -> Result<Cert, Error> {
        if one.fingerprint != other.fingerprint {
            return Err(Error::Refused("another-key"));
        }
        let (Some(a), Some(b)) = (read::<KeyRecord>(&one.data)?.pop(), read::<KeyRecord>(&other.data)?.pop()) else {
            return Err(Error::Malformed("fake"));
        };
        let newer = if b.stamp > a.stamp { b.clone() } else { a.clone() };
        let user_ids: BTreeSet<String> = a.user_ids.iter().chain(&b.user_ids).cloned().collect();
        cert_of(&KeyRecord { revoked: a.revoked || b.revoked, user_ids: user_ids.into_iter().collect(), ..newer })
    }

    fn join(&self, key: &SecretKey, _: Option<&SecretKey>, known: &Cert, limits: &Limits) -> Result<SecretKey, Error> {
        secret_of(&read::<KeyRecord>(&self.merge(known, &key.cert, limits)?.data)?.pop().ok_or(Error::Malformed("fake"))?)
    }

    fn only_address(&self, cert: &Cert, wanted: &str, _: &Limits) -> Result<Cert, Error> {
        let mut record = read::<KeyRecord>(&cert.data)?.pop().ok_or(Error::Malformed("fake"))?;
        record.user_ids.retain(|id| address::of_user_id(id).is_some_and(|own| address::same(&own, wanted)));
        record.user_ids.truncate(1);
        if record.user_ids.is_empty() {
            return Err(Error::Refused("user-id"));
        }
        cert_of(&record)
    }

    fn recipients(&self, message: &[u8], _: &Limits) -> Result<Recipients, Error> {
        let record = read::<MessageRecord>(message)?.pop().ok_or(Error::Malformed("fake"))?;
        Ok(Recipients { ids: record.ids.iter().filter_map(|id| KeyId::parse(id)).collect(), hidden: record.hidden.len() })
    }

    fn open(&self, message: &[u8], key: &SecretKey, certs: &dyn Certs, _: i64, limits: &Limits, _: &mut dyn Rng) -> Result<Opened, Error> {
        let record = read::<MessageRecord>(message)?.pop().ok_or(Error::Malformed("fake"))?;
        let own = encryption_id(&key.cert.fingerprint).hex();
        if !record.ids.contains(&own) && !record.hidden.contains(&own) {
            return Err(Error::KeyMissing);
        }
        if !record.protected {
            return Err(Error::Refused("no-integrity"));
        }
        let sealed = STANDARD.decode(&record.sealed).map_err(|_| Error::Damaged)?;
        let open = aead_open(AeadAlg::XChaCha20Poly1305, &box_key(), b"fake", &sealed, &CryptoLimits::default()).map_err(|_| Error::Damaged)?;
        let inside: Inside = serde_json::from_slice(&open).map_err(|_| Error::Damaged)?;
        let plain = STANDARD.decode(&inside.text).map_err(|_| Error::Damaged)?;
        crate::error::cap("plain", plain.len(), limits.plain)?;
        let signatures = inside.signatures.iter().map(|s| judge(s, &plain, certs)).collect::<Result<_, _>>()?;
        Ok(Opened { plain: SecretBytes::new(plain), signatures })
    }

    fn seal(&self, plain: &[u8], to: &[&Cert], signer: Option<&SecretKey>, now: i64, rng: &mut dyn Rng) -> Result<Vec<u8>, Error> {
        if to.is_empty() {
            return Err(Error::KeyMissing);
        }
        if to.iter().any(|cert| cert.for_encryption(now) != crate::engine::Validity::Valid) {
            return Err(Error::Refused("recipient-key"));
        }
        let inside = Inside { text: STANDARD.encode(plain), signatures: signer.map(|key| made_by(key, plain, now)).into_iter().collect() };
        let json = serde_json::to_vec(&inside).map_err(|_| Error::Malformed("fake"))?;
        let sealed = aead_seal(AeadAlg::XChaCha20Poly1305, &box_key(), b"fake", &json, &CryptoLimits::default(), rng)?;
        Ok(write(&MessageRecord {
            ids: to.iter().map(|cert| encryption_id(&cert.fingerprint).hex()).collect(),
            hidden: Vec::new(),
            protected: true,
            sealed: STANDARD.encode(sealed),
        }))
    }

    fn sign(&self, data: &[u8], key: &SecretKey, now: i64, _: &mut dyn Rng) -> Result<Detached, Error> {
        if key.cert.for_signing(now) != crate::engine::Validity::Valid {
            return Err(Error::Refused("signing-key"));
        }
        Ok(Detached { signature: write(&made_by(key, data, now)), micalg: "pgp-sha512" })
    }

    fn verify(&self, data: &[u8], signature: &[u8], certs: &dyn Certs, _: i64, limits: &Limits) -> Result<Vec<Found>, Error> {
        let records = read::<SignatureRecord>(signature)?;
        crate::error::cap("signatures", records.len(), limits.signatures)?;
        records.iter().map(|record| judge(record, data, certs)).collect()
    }
}
