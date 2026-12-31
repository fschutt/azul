//! The JSON a password manager is handed, and the JSON it answers with.

use azul_css::{AzString, OptionU8Vec, U8Vec};
use serde_json::{json, Value};

use super::*;
use crate::unified::passkey::byte_list;

fn bytes(b: &[u8]) -> U8Vec {
    U8Vec::from_vec(b.to_vec())
}

fn text(s: &str) -> AzString {
    AzString::from(s.to_string())
}

fn parsed(request: &str) -> Value {
    serde_json::from_str(request).expect("JSON")
}

#[test]
fn a_new_passkey_is_asked_for_as_the_web_asks() {
    let mut options = PasskeyCreateOptions::create(text("azlin.io"), bytes(&[1, 2, 255]), text("ada@example.org"), bytes(&[7; 16]));
    let plain = parsed(&create_request(&options));
    assert_eq!(plain["rp"], json!({ "id": "azlin.io", "name": "azlin.io" }));
    assert_eq!(plain["user"], json!({ "id": "AQL_", "name": "ada@example.org", "displayName": "ada@example.org" }));
    assert_eq!(plain["challenge"], "BwcHBwcHBwcHBwcHBwcHBw", "base64url without padding");
    assert_eq!(plain["pubKeyCredParams"][0]["alg"], -7);
    assert_eq!(plain["authenticatorSelection"], json!({ "residentKey": "required", "requireResidentKey": true, "userVerification": "preferred" }));
    assert_eq!(plain["extensions"], json!({ "prf": {} }), "can it?");
    assert!(plain.get("timeout").is_none());

    options.user_display_name = text("Ada \"L\"");
    options.exclude_credentials = byte_list(&[&[9, 9], &[8]]).expect("a list");
    options.attachment = PasskeyAttachment::Platform;
    options.timeout_ms = 60_000;
    options.prf_first = OptionU8Vec::Some(bytes(b"in"));
    let full = parsed(&create_request(&options));
    assert_eq!(full["user"]["displayName"], "Ada \"L\"");
    assert_eq!(full["excludeCredentials"], json!([{ "type": "public-key", "id": "CQk" }, { "type": "public-key", "id": "CA" }]));
    assert_eq!(full["authenticatorSelection"]["authenticatorAttachment"], "platform");
    assert_eq!((&full["timeout"], &full["extensions"]), (&json!(60_000), &json!({ "prf": { "eval": { "first": "aW4" } } })));
}

#[test]
fn a_sign_in_names_the_passkeys_and_their_inputs() {
    let mut options = PasskeyGetOptions::create(text("azlin.io"), bytes(&[7; 16]));
    let any = parsed(&get_request(&options));
    assert_eq!((&any["rpId"], &any["allowCredentials"]), (&json!("azlin.io"), &json!([])));
    assert!(any.get("extensions").is_none(), "nothing asked, nothing sent");

    options.allow_credentials = byte_list(&[&[9, 9]]).expect("a list");
    options.user_verification = PasskeyUserVerification::Required;
    options.prf_first = OptionU8Vec::Some(bytes(b"a"));
    options.prf_second = OptionU8Vec::Some(bytes(b"b"));
    options.prf_by_credential = byte_list(&[&[9, 9], b"own"]).expect("a list");
    let full = parsed(&get_request(&options));
    assert_eq!(full["userVerification"], "required");
    assert_eq!(
        full["extensions"]["prf"],
        json!({ "eval": { "first": "YQ", "second": "Yg" }, "evalByCredential": { "CQk": { "first": "b3du" } } })
    );
}

#[test]
fn an_answer_is_read_and_a_wrong_one_says_what_is_wrong() {
    let prf = base64url(&[5; 32]);
    let good = json!({
        "id": "CQk", "rawId": "CQk", "type": "public-key", "authenticatorAttachment": "platform",
        "response": { "clientDataJSON": "e30", "attestationObject": "oA==", "transports": ["internal"] },
        "clientExtensionResults": { "prf": { "enabled": true, "results": { "first": prf } } },
    });
    let read = registration(&good.to_string()).expect("a registration");
    assert_eq!((read.credential_id.as_slice(), read.client_data_json.as_slice()), (&[9, 9][..], &b"{}"[..]));
    assert_eq!(read.attestation_object, [0xa0], "padding is taken as well");
    assert_eq!((read.attachment, read.prf_enabled, read.prf_first), (PasskeyAttachment::Platform, true, Some(vec![5; 32])));

    let mut short = good.clone();
    short["clientExtensionResults"]["prf"]["results"]["first"] = json!("AA");
    assert_eq!(registration(&short.to_string()).expect("a registration").prf_first, None, "an output of one byte seals nothing");
    let mut bare = good.clone();
    bare.as_object_mut().expect("an object").remove("rawId");
    assert_eq!(registration(&bare.to_string()).expect("the id is enough").credential_id, [9, 9]);

    for (what, answer) in [
        ("no JSON", "passkey".to_string()),
        ("no object", "[]".to_string()),
        ("another kind", json!({ "type": "password", "id": "CQk" }).to_string()),
        ("no response", json!({ "type": "public-key", "id": "CQk" }).to_string()),
        ("no id", json!({ "type": "public-key", "response": { "clientDataJSON": "e30", "attestationObject": "oA" } }).to_string()),
        ("too much", " ".repeat(MAX_ANSWER + 1)),
    ] {
        assert!(registration(&answer).is_err(), "{what}");
        assert!(assertion(&answer).is_err(), "{what}");
    }
}

#[test]
fn an_assertion_is_read() {
    let answer = json!({
        "id": "CQk", "type": "public-key",
        "response": { "clientDataJSON": "e30", "authenticatorData": "AQ", "signature": "Ag", "userHandle": null },
        "clientExtensionResults": { "prf": { "results": { "first": base64url(&[1; 32]), "second": base64url(&[2; 32]) } } },
    });
    let read = assertion(&answer.to_string()).expect("an assertion");
    assert_eq!((read.authenticator_data, read.signature, read.user_handle), (vec![1], vec![2], Vec::new()));
    assert_eq!((read.prf_first, read.prf_second), (Some(vec![1; 32]), Some(vec![2; 32])));
}

#[test]
fn an_exception_is_the_error_a_browser_would_throw() {
    let dom = "androidx.credentials.TYPE_CREATE_PUBLIC_KEY_CREDENTIAL_DOM_EXCEPTION/androidx.credentials.TYPE_INVALID_STATE_ERROR";
    assert_eq!(android_status(dom), PasskeyStatus::InvalidState);
    assert_eq!(android_status("android.credentials.CreateCredentialException.TYPE_USER_CANCELED"), PasskeyStatus::NotAllowed);
    assert_eq!(android_status("android.credentials.GetCredentialException.TYPE_NO_CREDENTIAL"), PasskeyStatus::NoPasskey);
    let late = "androidx.credentials.TYPE_GET_PUBLIC_KEY_CREDENTIAL_DOM_EXCEPTION/androidx.credentials.TYPE_TIMEOUT_ERROR";
    assert_eq!(android_status(late), PasskeyStatus::TimedOut);
    assert_eq!(android_status("android.credentials.CreateCredentialException.TYPE_NO_CREATE_OPTIONS"), PasskeyStatus::NotAvailable);
    assert_eq!(android_status("android.credentials.GetCredentialException.TYPE_UNKNOWN"), PasskeyStatus::Unknown);
    assert_eq!(android_status(""), PasskeyStatus::Unknown);
}
