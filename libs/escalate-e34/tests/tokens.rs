//! A company says "this is Anna", and that opens a door. So a token counts only when this company has signed it for
//! us, for this browser and for now.
//!
//! The table of ordinary mistakes (a wrong issuer, no end, `alg: none`) stands beside the check itself, in
//! `libs/idtoken`. Here is what somebody writes who wants to get in: a head that leads the check to another key, a
//! token that was good for something else, and every single letter changed.

use azlin_escalate_e2::people::Dice;
use azlin_escalate_e34::provider::{
    b64, checked, claims, claims_with, claims_without, published, Key, AUDIENCE, ISSUER, NONCE, NOW,
};
use azlin_escalate_e34::{check, Fault};
use azlin_idtoken::{Expected, IdTokenError, KeySet, LEEWAY_SECONDS};
use serde_json::{json, Value};

fn good() -> Value {
    Value::Object(claims())
}

fn refused(what: &str, token: &str, keys: &KeySet, because: IdTokenError) -> Result<(), Fault> {
    match checked(token, keys) {
        Err(why) if why == because => Ok(()),
        Err(why) => Err(Fault(format!("{what}: refused for another reason: {why}"))),
        Ok(_) => Err(Fault(format!("{what}: the token counts"))),
    }
}

/// The good one, or the refusals below would say little.
#[test]
fn the_token_of_the_company_counts() -> Result<(), Fault> {
    let mut dice = Dice::new(1);
    for key in [Key::curve(&mut dice)?, Key::edwards(1)] {
        let keys = published(&[key.published("k")?])?;
        let token = checked(&key.ordinary("k", &good())?, &keys).map_err(Fault::at("Anna"))?;
        check("it is Anna", token.subject == "anna")?;
    }
    Ok(())
}

/// Somebody makes a key of his own and brings it along in the token, in each of the fields that a head can have for
/// that. The company's keys are the ones that the server fetched, and no others.
#[test]
fn a_token_that_brings_its_own_key() -> Result<(), Fault> {
    let mut dice = Dice::new(2);
    let company = Key::curve(&mut dice)?;
    let his = Key::curve(&mut dice)?;
    let keys = published(&[company.published("k")?])?;
    let his_key = his.published("k")?;
    let his_keys = json!({ "keys": [his_key.clone()] });
    let inline = format!(
        "data:application/json;base64,{}",
        b64(his_keys.to_string().as_bytes())
    );
    for (field, value) in [
        ("jwk", his_key),
        ("jku", json!("https://thief.example.net/keys")),
        ("jku", json!(inline)),
        ("x5u", json!("https://thief.example.net/cert")),
        ("x5c", json!(["MAoGCCqGSM49BAMC"])),
        ("typ", json!("JWT")),
    ] {
        for kid in [Some("k"), None] {
            let mut head = json!({"alg": "ES256", field: value.clone()});
            if let (Some(kid), Some(head)) = (kid, head.as_object_mut()) {
                head.insert(String::from("kid"), json!(kid));
            }
            let token = his.token(&head, &good())?;
            refused(field, &token, &keys, IdTokenError::Signature)?;
        }
    }
    Ok(())
}

/// The name of a key is a word from the token, so it says whatever its writer likes.
#[test]
fn a_confused_name_of_a_key() -> Result<(), Fault> {
    let mut dice = Dice::new(3);
    let company = Key::curve(&mut dice)?;
    let edwards = Key::edwards(3);
    let his = Key::curve(&mut dice)?;
    let keys = published(&[company.published("a")?, edwards.published("b")?])?;
    let alg = "ES256";
    for (what, kid, because) in [
        (
            "a name that nobody has",
            json!("c"),
            IdTokenError::UnknownKey,
        ),
        ("a path", json!("../../keys/a"), IdTokenError::UnknownKey),
        (
            "a question to a database",
            json!("a' OR '1'='1"),
            IdTokenError::UnknownKey,
        ),
        ("the empty name", json!(""), IdTokenError::UnknownKey),
        (
            "the key of another algorithm",
            json!("b"),
            IdTokenError::UnknownKey,
        ),
        (
            "the name with a zero behind it",
            json!("a\0"),
            IdTokenError::UnknownKey,
        ),
        ("the right name", json!("a"), IdTokenError::Signature),
        // These are no names, so every key of the algorithm is tried, and none of them has signed it.
        ("a number", json!(1), IdTokenError::Signature),
        ("a list", json!(["a"]), IdTokenError::Signature),
        ("null", Value::Null, IdTokenError::Signature),
    ] {
        let token = his.token(&json!({"alg": alg, "kid": kid}), &good())?;
        refused(what, &token, &keys, because)?;
    }
    // Two keys with one name, as some companies have it for a day. The token of either counts, and no third one.
    let next = Key::curve(&mut dice)?;
    let twins = published(&[company.published("a")?, next.published("a")?])?;
    for key in [&company, &next] {
        check(
            "one of two with one name",
            checked(&key.ordinary("a", &good())?, &twins).is_ok(),
        )?;
    }
    let token = his.ordinary("a", &good())?;
    refused(
        "a third one with the name",
        &token,
        &twins,
        IdTokenError::Signature,
    )
}

/// The head names an algorithm that does not ask for a secret, or it takes the public key for one.
#[test]
fn a_head_that_names_another_algorithm() -> Result<(), Fault> {
    let mut dice = Dice::new(4);
    let company = Key::curve(&mut dice)?;
    let keys = published(&[company.published("k")?])?;
    for alg in [
        "none", "NONE", "nOnE", "HS256", "HS384", "HS512", "ES256K", "ES384", "es256", "ES256 ",
        "PS256", "",
    ] {
        let head = json!({"alg": alg, "kid": "k"});
        // Even the signature of the company does not help a word that is not on the list.
        let token = company.token(&head, &good())?;
        refused(alg, &token, &keys, IdTokenError::Algorithm)?;
        let bare = format!(
            "{}.{}.",
            b64(head.to_string().as_bytes()),
            b64(good().to_string().as_bytes())
        );
        refused(alg, &bare, &keys, IdTokenError::Algorithm)?;
    }
    // The right word, and no signature at all.
    let head = json!({"alg": "ES256", "kid": "k"});
    let bare = format!(
        "{}.{}.",
        b64(head.to_string().as_bytes()),
        b64(good().to_string().as_bytes())
    );
    refused("no signature", &bare, &keys, IdTokenError::Signature)?;
    // Two words in one head, signed by a stranger. Whichever is read, his key is none of the company's.
    let his = Key::curve(&mut dice)?;
    for text in [
        r#"{"alg":"ES256","alg":"none","kid":"k"}"#,
        r#"{"alg":"none","alg":"ES256","kid":"k"}"#,
    ] {
        let token = his.token_of_text(text, &good().to_string())?;
        check(text, checked(&token, &keys).is_err())?;
    }
    // A field that has to be understood, and that we do not understand.
    let head = json!({"alg": "ES256", "kid": "k", "crit": ["b64"], "b64": false});
    let token = company.token(&head, &good())?;
    refused("crit", &token, &keys, IdTokenError::Form)
}

/// A token of last week, a token for the browser of somebody else, and one that the company made for another site.
/// All of them are true ones.
#[test]
fn a_true_token_for_something_else() -> Result<(), Fault> {
    let key = Key::edwards(5);
    let keys = published(&[key.published("k")?])?;
    let cases = [
        (
            "another browser",
            claims_with("nonce", json!("another-word")),
            IdTokenError::Nonce,
        ),
        ("no browser", claims_without("nonce"), IdTokenError::Nonce),
        (
            "a word and more",
            claims_with("nonce", json!(format!("{NONCE}x"))),
            IdTokenError::Nonce,
        ),
        (
            "two words",
            claims_with("nonce", json!([NONCE])),
            IdTokenError::Nonce,
        ),
        (
            "another site",
            claims_with("aud", json!("wiki")),
            IdTokenError::Audience,
        ),
        (
            "our site in capitals",
            claims_with("aud", json!("AZLIN")),
            IdTokenError::Audience,
        ),
        (
            "another site for us",
            claims_with("azp", json!("wiki")),
            IdTokenError::Audience,
        ),
        (
            "many sites",
            claims_with("aud", json!([AUDIENCE, "wiki"])),
            IdTokenError::Audience,
        ),
        (
            "no site",
            claims_with("aud", json!([])),
            IdTokenError::Audience,
        ),
        (
            "another company",
            claims_with("iss", json!("https://login.example.net")),
            IdTokenError::Issuer,
        ),
        (
            "nearly the company",
            claims_with("iss", json!(format!("{ISSUER}/"))),
            IdTokenError::Issuer,
        ),
        (
            "a list of companies",
            claims_with("iss", json!([ISSUER])),
            IdTokenError::Issuer,
        ),
        (
            "last week",
            claims_with("exp", json!(NOW - 7 * 86_400)),
            IdTokenError::Expired,
        ),
        (
            "an end as a text",
            claims_with("exp", json!("9999999999")),
            IdTokenError::Expired,
        ),
        (
            "an end below zero",
            claims_with("exp", json!(-1)),
            IdTokenError::Expired,
        ),
        (
            "an end beyond all numbers",
            claims_with("exp", json!(1e300)),
            IdTokenError::Expired,
        ),
        (
            "from tomorrow",
            claims_with("nbf", json!(NOW + 86_400)),
            IdTokenError::Future,
        ),
        (
            "made tomorrow",
            claims_with("iat", json!(NOW + 86_400)),
            IdTokenError::Future,
        ),
        (
            "nobody",
            claims_with("sub", json!("")),
            IdTokenError::Subject,
        ),
        (
            "a number for a person",
            claims_with("sub", json!(1)),
            IdTokenError::Subject,
        ),
        (
            "a very long person",
            claims_with("sub", json!("a".repeat(256))),
            IdTokenError::Subject,
        ),
    ];
    for (what, claims, because) in cases {
        refused(what, &key.ordinary("k", &claims)?, &keys, because)?;
    }
    Ok(())
}

/// The same token a second time. The word of the browser is used up after the first one, so the second sign-in
/// expects another word.
#[test]
fn a_token_a_second_time() -> Result<(), Fault> {
    let key = Key::edwards(6);
    let keys = published(&[key.published("k")?])?;
    let token = key.ordinary("k", &good())?;
    check("the first time", checked(&token, &keys).is_ok())?;
    let again = |nonce| {
        let expected = Expected {
            issuer: ISSUER,
            audience: AUDIENCE,
            nonce,
            now: NOW + 60,
        };
        azlin_idtoken::verify(&token, &keys, &expected).err()
    };
    check(
        "the second time",
        again("the-next-word") == Some(IdTokenError::Nonce),
    )?;
    // A server that has lost the word of the browser expects no word. That lets nobody in either.
    check("a lost word", again("") == Some(IdTokenError::Nonce))
}

/// The last second in which a token counts, with the leeway for a clock that is a little wrong.
#[test]
fn a_token_ends_in_its_second() -> Result<(), Fault> {
    let key = Key::edwards(7);
    let keys = published(&[key.published("k")?])?;
    let ends = NOW + 300 + LEEWAY_SECONDS;
    let token = key.ordinary("k", &good())?;
    let at = |now| {
        let expected = Expected {
            issuer: ISSUER,
            audience: AUDIENCE,
            nonce: NONCE,
            now,
        };
        azlin_idtoken::verify(&token, &keys, &expected).err()
    };
    check("one second before", at(ends - 1).is_none())?;
    check("at its end", at(ends) == Some(IdTokenError::Expired))?;
    check(
        "at the end of time",
        at(u64::MAX) == Some(IdTokenError::Expired),
    )
}

/// The company has a new key. While both are published both count, and then the old one does not. *Example:* it was
/// stolen, and that is why there is a new one.
#[test]
fn a_company_changes_its_key() -> Result<(), Fault> {
    let mut dice = Dice::new(8);
    let (old, new) = (Key::curve(&mut dice)?, Key::curve(&mut dice)?);
    let before = published(&[old.published("1")?])?;
    let both = published(&[old.published("1")?, new.published("2")?])?;
    let after = published(&[new.published("2")?])?;
    let (by_old, by_new) = (old.ordinary("1", &good())?, new.ordinary("2", &good())?);

    refused(
        "the new key is not known yet",
        &by_new,
        &before,
        IdTokenError::UnknownKey,
    )?;
    check(
        "both count",
        checked(&by_old, &both).is_ok() && checked(&by_new, &both).is_ok(),
    )?;
    refused(
        "the old key is gone",
        &by_old,
        &after,
        IdTokenError::UnknownKey,
    )?;
    // The thief of the old key gives it the name of the new one, or no name.
    let renamed = old.ordinary("2", &good())?;
    refused(
        "the old key under the new name",
        &renamed,
        &after,
        IdTokenError::Signature,
    )?;
    let nameless = old.token(&json!({"alg": "ES256"}), &good())?;
    refused(
        "the old key without a name",
        &nameless,
        &after,
        IdTokenError::Signature,
    )
}

/// Every letter of a good token, changed. No other text than the one that the company signed opens the door.
#[test]
fn every_letter_of_a_token_counts() -> Result<(), Fault> {
    let key = Key::edwards(9);
    let keys = published(&[key.published("k")?])?;
    let token = key.ordinary("k", &good())?;
    check("the good one", checked(&token, &keys).is_ok())?;
    for (place, letter) in token.char_indices() {
        for other in ['A', 'B', '.', '=', ' ', '\0', '~'] {
            if other == letter {
                continue;
            }
            let mut changed = String::with_capacity(token.len());
            changed.extend(token.chars().take(place));
            changed.push(other);
            changed.extend(token.chars().skip(place + 1));
            check(
                &format!("letter {place}, {letter:?} for {other:?}"),
                checked(&changed, &keys).is_err(),
            )?;
        }
    }
    for longer in [
        format!("{token}A"),
        format!("{token}="),
        format!("{token}."),
        format!("{token}.{token}"),
        format!(" {token}"),
        format!("{token}\n"),
        format!("Bearer {token}"),
    ] {
        check(&longer, checked(&longer, &keys).is_err())?;
    }
    for end in 0..token.len() {
        let shorter: String = token.chars().take(end).collect();
        check(&shorter, checked(&shorter, &keys).is_err())?;
    }
    Ok(())
}
