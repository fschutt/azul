//! A signed text: a header, one line of strict JSON, and the signature over the bytes of that line. Two signers: a publisher (the owner
//! key that signs pages, `azlin-sdt`) and an admin (the control key that signs the records of the proxies, `azlin-crypto`). The header is
//! part of what is signed, so a signature of one kind is no signature of another.

use azlin_sdt::{
    json::{self, Json},
    text::{hex, unhex_vec},
    OwnerKeys, Suite,
};
use azul_crypto::{
    registry::SUITE_STRONG_1024,
    sig::{self, SigSet, SigningKeys, VerifyKeys},
    Policy, Rng, SuiteId,
};

use crate::Refused;

/// The most bytes of the line.
pub(crate) const MAX_LINE_BYTES: usize = 8 * 1024;
/// The most bytes of a signed text (the keys and signatures of suite 3 are about 15 KiB in digits).
pub(crate) const MAX_TEXT_BYTES: usize = 48 * 1024;

fn malformed(why: &str) -> Refused {
    Refused::new("malformed", why)
}

fn publisher_message(suite: Suite, header: &str, line: &str) -> [u8; 32] {
    suite.digest(&[b"azlin-page-approval\0", header.as_bytes(), b"\0", line.as_bytes()])
}

/// The text of `value`, signed by a publisher.
pub(crate) fn by_publisher(header: &str, value: &Json, owner: &OwnerKeys, rng: &mut dyn Rng) -> Result<String, Refused> {
    let line = json::to_text(value);
    let failed = |error: azlin_sdt::SdtError| Refused::new("not-signed", error.detail);
    let signer = owner.suite.signer_public(&owner.signing_seed).map_err(failed)?;
    let signature = owner.suite.sign(&owner.signing_seed, &publisher_message(owner.suite, header, &line), rng).map_err(failed)?;
    Ok(format!("{header}\n{line}\nsuite {}\nsigner {}\nsignature {}\n", owner.suite.id(), hex(&signer), hex(&signature)))
}

/// The line of a text that a publisher signed, and the id of that publisher.
pub(crate) fn open_publisher(header: &str, text: &str) -> Result<(Json, [u8; 32]), Refused> {
    let (line, suite, signer, signature) = parts(header, text)?;
    let suite = u8::try_from(suite).ok().and_then(|id| Suite::from_id(id).ok()).filter(|suite| *suite == Suite::DEFAULT).ok_or_else(|| malformed("the suite is none this program takes"))?;
    if signer.len() != suite.signer_public_bytes() || signature.len() != suite.signature_bytes() || !suite.verify(&signer, &publisher_message(suite, header, line), &signature) {
        return Err(Refused::new("signature", "the signature does not hold"));
    }
    Ok((value_of(line)?, suite.publisher_id(&signer)))
}

/// The text of `value`, signed with an admin's control key.
pub(crate) fn by_admin(header: &str, value: &Json, keys: &SigningKeys, now: u64, rng: &mut dyn Rng) -> Result<String, Refused> {
    let line = json::to_text(value);
    let set = sig::sign(&Policy::strongest().at(now), keys, header, line.as_bytes(), rng).map_err(|error| Refused::new("not-signed", format!("the control key did not sign: {error:?}")))?;
    let public = keys.verify_keys();
    Ok(format!("{header}\n{line}\nsuite {}\nsigner {}\nsignature {}\n", public.suite.0, hex(&public.to_bytes()), hex(&set.to_bytes())))
}

/// The line of a text that an admin signed, and the public key that did.
pub(crate) fn open_admin(header: &str, text: &str, now: u64) -> Result<(Json, VerifyKeys), Refused> {
    let (line, suite, signer, signature) = parts(header, text)?;
    if SuiteId(suite) != SUITE_STRONG_1024 {
        return Err(malformed("the suite is none this program takes"));
    }
    let keys = VerifyKeys::from_bytes(SuiteId(suite), &signer).map_err(|_| malformed("the key has not the size of its suite"))?;
    let policy = Policy::strongest().at(now);
    let set = SigSet::from_bytes(&signature, &policy.limits).map_err(|_| malformed("the signature is no signature set"))?;
    if set.suite != keys.suite || !sig::verify(&policy, &keys, header, line.as_bytes(), &set).is_verified() {
        return Err(Refused::new("signature", "the signature does not hold"));
    }
    Ok((value_of(line)?, keys))
}

/// The five lines of a signed text: the JSON, the suite, the key and the signature.
fn parts<'a>(header: &str, text: &'a str) -> Result<(&'a str, u16, Vec<u8>, Vec<u8>), Refused> {
    if text.len() > MAX_TEXT_BYTES {
        return Err(malformed("the text is too long"));
    }
    let mut lines = text.strip_suffix('\n').ok_or_else(|| malformed("the text does not end with a line break"))?.split('\n');
    if lines.next() != Some(header) {
        return Err(malformed("the text has another header"));
    }
    let line = lines.next().filter(|line| line.len() <= MAX_LINE_BYTES).ok_or_else(|| malformed("the line is missing or too long"))?;
    let mut field = |name: &str| lines.next().and_then(|line| line.strip_prefix(name)).and_then(|rest| rest.strip_prefix(' ')).ok_or_else(|| malformed("a line is missing"));
    let suite = field("suite")?.parse::<u16>().map_err(|_| malformed("the suite is no number"))?;
    let signer = unhex_vec(field("signer")?).ok_or_else(|| malformed("the key is not hexadecimal text"))?;
    let signature = unhex_vec(field("signature")?).ok_or_else(|| malformed("the signature is not hexadecimal text"))?;
    if lines.next().is_some() {
        return Err(malformed("the text has more lines than it should"));
    }
    Ok((line, suite, signer, signature))
}

fn value_of(line: &str) -> Result<Json, Refused> {
    let value = json::parse(line.as_bytes(), MAX_LINE_BYTES).map_err(|error| malformed(&error.detail))?;
    if json::to_text(&value) != line {
        return Err(malformed("the line is not written the one way it is written"));
    }
    Ok(value)
}

/// The members of a line, read strictly: each one by its name, and no other.
pub(crate) struct Fields<'a> {
    value: &'a Json,
}

impl<'a> Fields<'a> {
    /// The members of `value`, which are exactly `names` in this order.
    pub(crate) fn of(value: &'a Json, names: &[&str]) -> Result<Fields<'a>, Refused> {
        let members = value.as_obj().ok_or_else(|| malformed("the line is no object"))?;
        if members.len() != names.len() || members.iter().zip(names).any(|((have, _), want)| have != want) {
            return Err(malformed("the line has other members"));
        }
        Ok(Fields { value })
    }

    pub(crate) fn text(&self, name: &str, max: usize) -> Result<&'a str, Refused> {
        self.value.get(name).and_then(Json::as_str).filter(|text| text.len() <= max).ok_or_else(|| malformed(&format!("{name} is no text, or too long")))
    }

    pub(crate) fn number(&self, name: &str) -> Result<u64, Refused> {
        self.value.get(name).and_then(Json::as_int).ok_or_else(|| malformed(&format!("{name} is no number")))
    }

    pub(crate) fn flag(&self, name: &str) -> Result<bool, Refused> {
        self.value.get(name).and_then(Json::as_bool).ok_or_else(|| malformed(&format!("{name} is no boolean")))
    }

    pub(crate) fn digits<const N: usize>(&self, name: &str) -> Result<[u8; N], Refused> {
        azlin_sdt::text::unhex::<N>(self.text(name, 2 * N)?).ok_or_else(|| malformed(&format!("{name} is not {} hexadecimal digits", 2 * N)))
    }

    /// A line of words as [`crate::plain`] makes it: a text that would be changed by it is refused, so nothing hidden is signed.
    pub(crate) fn words(&self, name: &str, max: usize) -> Result<String, Refused> {
        let text = self.text(name, max)?;
        if crate::plain(text, max) != text {
            return Err(malformed(&format!("{name} is not plain words")));
        }
        Ok(text.to_string())
    }
}

/// An object of these members.
pub(crate) fn object(members: Vec<(&str, Json)>) -> Json {
    Json::Obj(members.into_iter().map(|(name, value)| (name.to_string(), value)).collect())
}

pub(crate) fn words(text: &str) -> Json {
    Json::Str(text.to_string())
}

#[cfg(test)]
#[path = "signed_test.rs"]
mod tests;
