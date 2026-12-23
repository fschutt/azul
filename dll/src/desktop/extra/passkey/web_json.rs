//! A passkey request and its answer as the JSON of WebAuthn level 3 (`PublicKeyCredentialCreationOptionsJSON`,
//! `RegistrationResponseJSON` and their two sisters): what Android's Credential Manager hands to the person's password manager and
//! gets back from it. Bytes are base64url without padding. Tested on every host.

use azul_css::{OptionU8Vec, U8Vec};
use azul_layout::auth_session::{base64url, base64url_bytes};
use serde_json::{json, Map, Value};

use super::answer::{RawAssertion, RawRegistration};
use crate::unified::passkey::{
    parse_byte_list, parse_prf_by_credential, PasskeyAttachment, PasskeyCreateOptions, PasskeyGetOptions, PasskeyResidentKey,
    PasskeyStatus, PasskeyUserVerification, COSE_EDDSA, COSE_ES256,
};

/// The most an answer may have (bytes): it comes from another app.
const MAX_ANSWER: usize = 1 << 20;

const fn verification(wanted: PasskeyUserVerification) -> &'static str {
    match wanted {
        PasskeyUserVerification::Required => "required",
        PasskeyUserVerification::Preferred => "preferred",
        PasskeyUserVerification::Discouraged => "discouraged",
    }
}

/// A byte list as credential descriptors.
fn descriptors(list: &U8Vec) -> Vec<Value> {
    let ids = parse_byte_list(list.as_slice()).unwrap_or_default();
    ids.into_iter().map(|id| json!({ "type": "public-key", "id": base64url(id) })).collect()
}

/// The PRF inputs as `eval`; `None` without a first one.
fn inputs(first: &OptionU8Vec, second: &OptionU8Vec) -> Option<Value> {
    let mut eval = Map::new();
    eval.insert("first".into(), base64url(first.as_ref()?.as_slice()).into());
    if let Some(second) = second.as_ref() {
        eval.insert("second".into(), base64url(second.as_slice()).into());
    }
    Some(Value::Object(eval))
}

fn with_timeout(mut request: Value, timeout_ms: u32) -> String {
    if timeout_ms != 0 {
        request["timeout"] = json!(timeout_ms);
    }
    request.to_string()
}

/// The request of `Passkey::create`. The `prf` extension is always asked for: the answer says whether the passkey can do it.
#[must_use]
pub(crate) fn create_request(options: &PasskeyCreateOptions) -> String {
    let resident = match options.resident_key {
        PasskeyResidentKey::Required => "required",
        PasskeyResidentKey::Preferred => "preferred",
        PasskeyResidentKey::Discouraged => "discouraged",
    };
    let mut selection = json!({
        "residentKey": resident,
        "requireResidentKey": options.resident_key == PasskeyResidentKey::Required,
        "userVerification": verification(options.user_verification),
    });
    match options.attachment {
        PasskeyAttachment::Any => {}
        PasskeyAttachment::Platform => selection["authenticatorAttachment"] = json!("platform"),
        PasskeyAttachment::CrossPlatform => selection["authenticatorAttachment"] = json!("cross-platform"),
    }
    let mut prf = json!({});
    if let Some(eval) = inputs(&options.prf_first, &options.prf_second) {
        prf["eval"] = eval;
    }
    let request = json!({
        "rp": { "id": options.rp_id.as_str(), "name": options.rp_name.as_str() },
        "user": {
            "id": base64url(options.user_id.as_slice()),
            "name": options.user_name.as_str(),
            "displayName": display_name(options),
        },
        "challenge": base64url(options.challenge.as_slice()),
        "pubKeyCredParams": [
            { "type": "public-key", "alg": COSE_ES256 },
            { "type": "public-key", "alg": COSE_EDDSA },
        ],
        "excludeCredentials": descriptors(&options.exclude_credentials),
        "authenticatorSelection": selection,
        "attestation": "none",
        "extensions": { "prf": prf },
    });
    with_timeout(request, options.timeout_ms)
}

/// `user.displayName`, else the name.
#[must_use]
pub(crate) fn display_name(options: &PasskeyCreateOptions) -> &str {
    Some(options.user_display_name.as_str()).filter(|name| !name.is_empty()).unwrap_or(options.user_name.as_str())
}

/// The request of `Passkey::get`.
#[must_use]
pub(crate) fn get_request(options: &PasskeyGetOptions) -> String {
    let mut request = json!({
        "rpId": options.rp_id.as_str(),
        "challenge": base64url(options.challenge.as_slice()),
        "allowCredentials": descriptors(&options.allow_credentials),
        "userVerification": verification(options.user_verification),
    });
    let mut prf = Map::new();
    if let Some(eval) = inputs(&options.prf_first, &options.prf_second) {
        prf.insert("eval".into(), eval);
    }
    let own = parse_prf_by_credential(options.prf_by_credential.as_slice()).unwrap_or_default();
    if !own.is_empty() {
        let own: Map<String, Value> = own.into_iter().map(|(id, input)| (base64url(id), json!({ "first": base64url(input) }))).collect();
        prf.insert("evalByCredential".into(), own.into());
    }
    if !prf.is_empty() {
        request["extensions"] = json!({ "prf": prf });
    }
    with_timeout(request, options.timeout_ms)
}

/// The answer's object; a text that is too long, no JSON or no public key credential is none.
fn credential(text: &str) -> Result<Value, String> {
    if text.len() > MAX_ANSWER {
        return Err(format!("the answer has {} bytes", text.len()));
    }
    let answer: Value = serde_json::from_str(text).map_err(|e| format!("the answer is no JSON: {e}"))?;
    match answer["type"].as_str() {
        None | Some("public-key") if answer.is_object() => Ok(answer),
        _ => Err("the answer is no public key credential".to_string()),
    }
}

fn needed(at: &Value, name: &str) -> Result<Vec<u8>, String> {
    optional(at, name).ok_or_else(|| format!("the answer has no {name}"))
}

/// The bytes of a field; `None` when it is not there or not base64url.
fn optional(at: &Value, name: &str) -> Option<Vec<u8>> {
    base64url_bytes(at[name].as_str()?)
}

/// `rawId`, which is `id` in bytes: some password managers send only that.
fn id_of(answer: &Value) -> Result<Vec<u8>, String> {
    optional(answer, "rawId").or_else(|| optional(answer, "id")).filter(|id| !id.is_empty()).ok_or_else(|| "the answer has no id".to_string())
}

/// The PRF outputs. WebAuthn's have 32 bytes; anything else is none.
fn outputs(prf: &Value) -> (Option<Vec<u8>>, Option<Vec<u8>>) {
    let output = |name| optional(&prf["results"], name).filter(|bytes| bytes.len() == 32);
    (output("first"), output("second"))
}

/// The answer to `Passkey::create`.
///
/// # Errors
///
/// What is wrong with the answer.
pub(crate) fn registration(text: &str) -> Result<RawRegistration, String> {
    let answer = credential(text)?;
    let response = &answer["response"];
    let prf = &answer["clientExtensionResults"]["prf"];
    let (prf_first, prf_second) = outputs(prf);
    Ok(RawRegistration {
        credential_id: id_of(&answer)?,
        client_data_json: needed(response, "clientDataJSON")?,
        attestation_object: needed(response, "attestationObject")?,
        attachment: match answer["authenticatorAttachment"].as_str() {
            Some("platform") => PasskeyAttachment::Platform,
            Some("cross-platform") => PasskeyAttachment::CrossPlatform,
            _ => PasskeyAttachment::Any,
        },
        prf_enabled: prf["enabled"].as_bool().unwrap_or(prf_first.is_some()),
        prf_first,
        prf_second,
    })
}

/// The answer to `Passkey::get`.
///
/// # Errors
///
/// What is wrong with the answer.
pub(crate) fn assertion(text: &str) -> Result<RawAssertion, String> {
    let answer = credential(text)?;
    let response = &answer["response"];
    let (prf_first, prf_second) = outputs(&answer["clientExtensionResults"]["prf"]);
    Ok(RawAssertion {
        credential_id: id_of(&answer)?,
        user_handle: optional(response, "userHandle").unwrap_or_default(),
        client_data_json: needed(response, "clientDataJSON")?,
        authenticator_data: needed(response, "authenticatorData")?,
        signature: needed(response, "signature")?,
        prf_first,
        prf_second,
    })
}

/// The type of a Credential Manager exception as a status: the framework's own ones, and the name of a DOMException a password
/// manager answers with (`androidx.credentials...DOM_EXCEPTION/androidx.credentials.TYPE_INVALID_STATE_ERROR`).
#[must_use]
pub(crate) fn android_status(kind: &str) -> PasskeyStatus {
    match kind.rsplit(['.', '/']).next().unwrap_or_default() {
        // `TYPE_NO_CREDENTIAL`: no passkey for this site, which a browser says the same way as a cancel
        "TYPE_USER_CANCELED" | "TYPE_INTERRUPTED" | "TYPE_NO_CREDENTIAL" | "TYPE_NOT_ALLOWED_ERROR" | "TYPE_TIMEOUT_ERROR" => {
            PasskeyStatus::NotAllowed
        }
        "TYPE_NO_CREATE_OPTIONS" => PasskeyStatus::NotAvailable,
        "TYPE_ABORT_ERROR" => PasskeyStatus::Abort,
        "TYPE_INVALID_STATE_ERROR" => PasskeyStatus::InvalidState,
        "TYPE_NOT_SUPPORTED_ERROR" => PasskeyStatus::NotSupported,
        "TYPE_SECURITY_ERROR" => PasskeyStatus::Security,
        "TYPE_CONSTRAINT_ERROR" => PasskeyStatus::Constraint,
        _ => PasskeyStatus::Unknown,
    }
}

#[cfg(test)]
#[path = "web_json_test.rs"]
mod tests;
