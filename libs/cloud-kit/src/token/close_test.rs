use azlin_contract::ClosingState;

use super::*;
use crate::{
    recovery::RecoveryKey,
    tests::{json as json_reply, Fake, Shared, TOKEN},
};

const COOLING: &str = r#"{"receipt": "cl_k3f9x2mq7a", "state": "cooling_off", "erase_at": "2027-01-15T00:00:00Z"}"#;

fn body(call: &HttpCall) -> Value {
    serde_json::from_slice(&call.body).unwrap()
}

/// The recovery code signs the drive and a new nonce, no drive token is sent, and a plan that pays for the drive
/// is ended before.
#[test]
fn a_drive_is_closed_with_its_recovery_code_after_its_plan_ended() {
    let fake = Fake::new(|call, _| {
        Ok(json_reply(200, if call.url.ends_with("/cancel") { "{}" } else { COOLING }))
    });
    let transport = Shared(fake.clone());
    let server = TokenServer::new(TOKEN, &transport).unwrap();
    let key = RecoveryKey::derive(&[7; 16], "d_abc123");
    let plan = RunningPlan { checkout_id: "ck_1", issue_key: "a-key" };
    assert!(!format!("{plan:?}").contains("a-key"));
    let closing = server
        .close_drive("d_abc123", &[plan], |message| Ok(key.sign_base64(message)))
        .unwrap();
    assert_eq!((closing.receipt.as_str(), closing.state), ("cl_k3f9x2mq7a", ClosingState::CoolingOff));
    let calls = fake.calls();
    let urls: Vec<&str> = calls.iter().map(|c| c.url.trim_start_matches(TOKEN)).collect();
    assert_eq!(urls, ["/v1/checkout/ck_1/cancel", "/v1/drives/d_abc123/close"]);
    assert!(calls[1].headers.iter().all(|(name, _)| !name.eq_ignore_ascii_case("authorization")));
    let sent = body(&calls[1]);
    let nonce = sent["nonce"].as_str().unwrap();
    assert_eq!(nonce.len(), 32);
    assert_eq!(sent["signature"], key.sign_base64(format!("close:d_abc123:{nonce}").as_bytes()));
}

/// A plan that goes on would take money for a drive that is gone.
#[test]
fn a_drive_whose_plan_does_not_end_is_not_closed() {
    let fake = Fake::new(|_, _| Ok(json_reply(503, r#"{"error": "provider_unavailable"}"#)));
    let transport = Shared(fake.clone());
    let server = TokenServer::new(TOKEN, &transport).unwrap();
    let plan = RunningPlan { checkout_id: "ck_1", issue_key: "a-key" };
    let refused = server.close_drive("d_abc123", &[plan], |_| Ok("sig".into()));
    assert!(refused.is_err());
    assert!(fake.calls().iter().all(|c| !c.url.ends_with("/close")));
    // and a code that cannot sign ends no plan
    let before = fake.calls().len();
    let unsigned = server.close_drive("d_abc123", &[plan], |_| Err("a wrong code".into()));
    assert!(matches!(unsigned, Err(TokenError::Config(_))));
    assert_eq!(fake.calls().len(), before);
}

#[test]
fn a_closing_is_called_off_by_a_device_or_by_the_code_and_looked_up_by_its_receipt() {
    let fake = Fake::new(|call, _| {
        Ok(json_reply(200, if call.url.contains("/closings/") {
            r#"{"receipt": "cl_1", "state": "erased", "erase_at": "2027-01-15T00:00:00Z", "erased_at": "2027-01-18T00:00:00Z"}"#
        } else {
            r#"{"receipt": "cl_1", "state": "cancelled", "erase_at": "2027-01-15T00:00:00Z"}"#
        }))
    });
    let transport = Shared(fake.clone());
    let server = TokenServer::new(TOKEN, &transport).unwrap();
    assert_eq!(server.close_cancel("d_abc123", "dt_f.1.secret").unwrap().state, ClosingState::Cancelled);
    let signed = |message: &[u8]| {
        let text = String::from_utf8(message.to_vec()).unwrap();
        assert!(text.starts_with("close-cancel:d_abc123:"), "{text}");
        Ok(String::from("sig"))
    };
    assert_eq!(server.close_cancel_signed("d_abc123", signed).unwrap().state, ClosingState::Cancelled);
    let over = server.closing(" cl_1 ").unwrap();
    assert_eq!(over.state, ClosingState::Erased);
    assert!(over.erased_at.is_some());
    let calls = fake.calls();
    let bearer = |n: usize| calls[n].headers.iter().any(|(name, _)| name.eq_ignore_ascii_case("authorization"));
    assert!(bearer(0) && !bearer(1) && !bearer(2));
    assert!(server.closing("../drives").is_err(), "a receipt is no path");
}
