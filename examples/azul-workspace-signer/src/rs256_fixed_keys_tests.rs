//! Tests that need a key of a size the signer does not make (1024 bits) or a third key that nobody
//! published. The keys are fixed here, made once with OpenSSL (`genpkey`, then `pkcs8 -topk8`), as
//! the base64 of their DER bytes: no PEM markers, like the throw-away keys. The signer makes no
//! 1024-bit key and `azul-crypto` reads none, so these tests read the bytes of one.

use crate::{
    dnskey::{parse, DnsKeyError, CHUNK},
    rs256::{base64_decode, Algorithm, KeyError, PrivateKey, PublicKey},
    service::{valid_key_name, KeyEntry, Mode, SetupError, SignerService, DEFAULT_KEY_NAME},
    throwaway::{is_throwaway, key_one, key_two},
};

/// A 1024-bit RSA key (PKCS#8): below the range, so it is never read.
const SMALL_PKCS8: &str = concat!(
    "MIICeAIBADANBgkqhkiG9w0BAQEFAASCAmIwggJeAgEAAoGBAN/HX1gEhqZOXfn9bJ8TX//BNhGbn8OGq/AhnAIQa1fFLqVMnJFGlhzt9Ssq3O7NH9Ko3NHUBRYzEUmk55S3HHjDxO0+ZpvxKk0SGFEZ+L1OI6m/4JvXSlslwqzWtgeF3iOHUJ0onZUzTYR2QS+ELAe+oo7wsoZ/T4WEEQz7w7pNAgMBAAECgYEAhjOj6z4znjLrSwv/g1r0PIYbre2dn335STZuwBImvelj8wAB+WHSjqDqYiv/eTsM9aINY8z6C/kuSfMaauZxrJ/ZoQPIcJWKp5W6j7z/Y8ywnyXAI0+bCAVVlYEePFDqSwuJ02XG5LLz04shqkQJ7ymXbgrnK6FqqCy9GxCa74UCQQD1HLsgrHQzdfVQD5ZNzCAFzTlCwpWwFpptkknVw8906nTRXFlmqBRNyrUWnogg8rHqPxZKJJ6zYxxs74w2/atPAkEA6bgM7YmP6VmQOJDW1aM2phwXsb6WfnEUb2I6pDjB4mOyAfevR07VQPuthEW+JCOyNQgv34UdgnMIvXiC9zApowJBAOpNr5c5Is76aChC7iOqB8Zj+eOWTC6KPM6W81uTFSGm6UokZBVcgCQorFhV7LzKIkZQTgdL4CSMjmSXzEnYzMMCQCSFhzejNGLRhRDhyUBvFb4VS7qRvrCZeQkCv4kj+WAoFgvqqXAqKHbUHUQ7JcA9974Dvn9eLMNSuH3rFAQOeaMCQQDpa+4vSvfonWK09TlAjpXnVJ/xh38CahCEm95oosF2ox2/eAbttyh8S2kPbRQA+HwpDMu/2ncWr7jsmKD9AVLJ"
);

/// The `SubjectPublicKeyInfo` of the 1024-bit key above.
const SMALL_SPKI: &str = "MIGfMA0GCSqGSIb3DQEBAQUAA4GNADCBiQKBgQDfx19YBIamTl35/WyfE1//wTYRm5/DhqvwIZwCEGtXxS6lTJyRRpYc7fUrKtzuzR/SqNzR1AUWMxFJpOeUtxx4w8TtPmab8SpNEhhRGfi9TiOpv+Cb10pbJcKs1rYHhd4jh1CdKJ2VM02EdkEvhCwHvqKO8LKGf0+FhBEM+8O6TQIDAQAB";

/// A third 2048-bit key (PKCS#8) that is not one of the two throw-away keys: "a key nobody published".
const THIRD_PKCS8: &str = concat!(
    "MIIEvAIBADANBgkqhkiG9w0BAQEFAASCBKYwggSiAgEAAoIBAQDKykAH5too83NzHwdZUubuHbNxCgYfbg9y1EKoGlbZRYnYdU/CaymKPrgD5SMokVV5IuJtWebkoWJHkPDGpJlPK04YwFeJlNa6uyzV1wH2c2ka0UI05CeRV4t3T4qwylZFyj5kLvOVrCEV/75uDJnmg1gVnNqlc8s/9YvZjRNeCTd/kr/TcglcneJ4dzHfKVcrygWsGL3ySErZYYkjWeWtHCtdTO4fIT7d79zdqvJOg8bLzJJ47UpisLhsGTUZo2t6iYhWvQuY64tSGM0aedORpJqxWueAaC7MNxPMXM5rU0bocg+DAlvroQHJqxRoYTCIYZPFfaMLiEKZ4TzpcVOVAgMBAAECggEAVTPf7lH8xGrxTWOyk0GlPFOnUq26/9ae0AjFztpuNhClB5jWf6HFzMtoRl6uRHu3tVNGXlqBC/uQjvAjcdqzfVN9FyItRWWPSNqezmPtc65u8TENx6o6w7LMKr91Tq1czSrZxv8BIhg1uIgA6z0JJpR13HLQXObHdWKGNUw0YHPv5cS64UIOZrTYvKHheDtYDpSz+2Zwp02xqraq5Uff2Aku5BIqWNAy79TnJdXaXtrhSNJ1IOhqTc2YN0p+qQIv8ZDW+agYmY4byXl9ZdvlM2O++mIFchlN8dXCjlpmi+KpwA8VFkpvXruIc9ANVzSnZYWfokfIhea0TnkQW6MZCwKBgQD1xC9t9+UomNfTQ+O/7Eg4Xpqdr75VYnWePU4cdLQFmWkLSHHQHENOyO6xUlfU2KKTOV0Tct9SprGpzcBeoIYEyZbEMiVt+M9IEji4NduekHzC4iaVdHcXYzdU/AZVKe7Z/Exs2ipuMrc7KeywmfV3zc52Mo/GsJuJcp+SejbEjwKBgQDTO/JqHlT2vGh3VAzXRaOfPdJXfLNAPPIJy5XmHKrNNZeNA1qHqw0FRkRFo5JL0rfVL6NEefrEasORytAjc/YGFTI5HBIgMAz3PrqtC8PrjgtSHbWBUQtxknBaTBsOkGRxXBhGLFwhuCk43jmJpdII/StmgE7O2EQU2CAjK1UfmwKBgC3OhiSR+rVJX5ix46Ym7QMMpvbTBb+2XUPEG2X0XoVYpZqDwyrNycHKc6q7NUGnqw2TuIRiebtW9HA4uC0q8C++PwqMaiuIH2JIeyfiae+w8IAGVLiwf23tgSem3atL6IfanYgAVb46V6qAUuxLldPhmSSwodmfmy3QHmvXuZODAoGAB+MSHxI42+mXAPWbcSJBhL2bL/cQ/lIIO4Nlem0Rl43rtbEtXSlu2AaSoAMGgFxCzuvzbagcS98spDHtaZV31yxNbsJ0js0cftLRx4pL62ynUY6Ya1aqVbhBB64VyIptpanpoh0f54Zny57IiTIu0HUbfL1HtANxL1IOiSGiEQcCgYAouxJ8kPBQMAPeaZ29u2dSQiH4TE6YhtPefprRxVEhGP3MtNoDvUH+zhwg3qmPH8Iv/gsc2M4a6Ch4Ab2pWLrVhNMZj24TnXuIs9vHynrFIxp19Zx0MsIkM9GD/mXOYAF+rqvtnlCLXPYBFbZ9jzNaPDBvKec41Y1OFtvyyLRUOw=="
);

fn entry(name: &str, private: PrivateKey) -> KeyEntry {
    KeyEntry { name: name.to_string(), algorithm: Algorithm::RsaSha256, private }
}

fn third_key() -> PrivateKey {
    PrivateKey::from_text(THIRD_PKCS8).unwrap()
}

#[test]
fn a_1024_bit_private_key_is_refused_with_its_size() {
    assert_eq!(PrivateKey::from_text(SMALL_PKCS8).unwrap_err(), KeyError::TooSmall { bits: 1024 });
    let text = PrivateKey::from_text(SMALL_PKCS8).unwrap_err().to_string();
    assert!(text.contains("1024") && text.contains("2048"), "{text}");
    assert!(!text.contains(&SMALL_PKCS8[40..80]), "no part of the key in the words");
}

#[test]
fn a_1024_bit_public_key_is_refused_with_its_size() {
    let der = base64_decode(SMALL_SPKI).unwrap();
    assert_eq!(PublicKey::from_spki_der(&der).unwrap_err(), KeyError::TooSmall { bits: 1024 });
}

#[test]
fn a_public_key_of_a_size_inside_the_range_keeps_its_bytes_and_its_size() {
    for key in [key_one(), key_two(), third_key()] {
        let public = key.public();
        let der = public.to_spki_der().unwrap();
        let read = PublicKey::from_spki_der(&der).unwrap();
        assert_eq!(read, public);
        assert_eq!(read.bits(), 2048);
        assert_eq!(read.to_spki_der().unwrap(), der);
    }
    assert_ne!(third_key().public(), key_one().public());
    assert_ne!(third_key().public(), key_two().public());
}

#[test]
fn a_public_key_prints_its_size_and_not_its_bytes() {
    let shown = format!("{:?}", third_key().public());
    assert!(shown.contains("2048"), "{shown}");
    assert!(!shown.contains("MII"), "{shown}");
}

#[test]
fn a_key_of_1024_bits_in_dns_is_refused_with_its_size() {
    let records: Vec<String> =
        SMALL_SPKI.as_bytes().chunks(CHUNK).enumerate().map(|(n, piece)| format!("p={},a=RS256,d={}", n + 1, String::from_utf8_lossy(piece))).collect();
    assert_eq!(records.len(), 2, "the small key needs two records");
    assert_eq!(parse(&records).unwrap_err(), DnsKeyError::Key(KeyError::TooSmall { bits: 1024 }));
}

#[test]
fn a_third_key_that_nobody_published_is_not_a_throwaway_key() {
    assert!(!is_throwaway(&third_key().public()));
    assert!(is_throwaway(&key_one().public()));
}

#[test]
fn a_service_needs_a_key_with_a_proper_name_and_a_production_service_refuses_a_published_key_but_takes_a_fresh_one() {
    assert_eq!(SignerService::new(Vec::new(), 30, Mode::Dev).err(), Some(SetupError::NoKey));
    for bad in ["", "_dcpubkey", "dcpubkeyv1", "_dcpubkeyV1", "_dcpubkey v1", "_dcpubkey.v1", "_dcpubkeyv1._domainkey", &format!("_dcpubkey{}", "a".repeat(25))] {
        assert!(!valid_key_name(bad), "{bad:?}");
        assert!(matches!(SignerService::new(vec![entry(bad, key_one())], 30, Mode::Dev).err(), Some(SetupError::KeyName(_))), "{bad:?}");
    }
    for good in ["_dcpubkeyv1", "_dcpubkeyv2", "_dcpubkey2027", "_dcpubkeya"] {
        assert!(valid_key_name(good), "{good}");
    }
    assert_eq!(
        SignerService::new(vec![entry("_dcpubkeyv1", key_one()), entry("_dcpubkeyv1", key_two())], 30, Mode::Dev).err(),
        Some(SetupError::DuplicateKeyName("_dcpubkeyv1".to_string()))
    );
    assert_eq!(SignerService::new(vec![entry(DEFAULT_KEY_NAME, key_one())], 30, Mode::Production).err(), Some(SetupError::ThrowawayKey));
    assert_eq!(SignerService::new(vec![entry(DEFAULT_KEY_NAME, key_two())], 30, Mode::Production).err(), Some(SetupError::ThrowawayKey));
    assert!(SignerService::new(vec![entry(DEFAULT_KEY_NAME, third_key())], 30, Mode::Production).is_ok(), "a key nobody published is fine");
    assert!(SetupError::ThrowawayKey.to_string().contains("throw-away"));
}

#[test]
fn the_third_key_signs_and_its_public_half_verifies() {
    let key = third_key();
    let signature = key.sign(b"message").unwrap();
    assert_eq!(signature.len(), 256);
    assert!(key.public().verify(b"message", &signature));
    assert!(!key.public().verify(b"another message", &signature));
    assert!(!key_one().public().verify(b"message", &signature));
}
