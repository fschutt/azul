//! What the tests share: keys, devices, a phone and a computer paired on the network in memory, and the
//! lines of an image. The seeds are one repeated byte: nothing here is a key of anybody.

use crate::approval::{approvers_document, ApproverSet};
use crate::approve::Desk;
use crate::bytes::{hex, sha256};
use crate::device::{device_id, DeviceInfo, DeviceKey, Method, Platform, SoftwareKey, Tier};
use crate::pair::{phone_pair, ComputerPairing, PairedComputer, PairedPhone};
use crate::transport::memory::Net;
use crate::transport::EndpointId;
use crate::{QrPayload, ALPN_PAIR};

/// The endpoint id of the computer in every test.
pub const COMPUTER: EndpointId = [1; 32];
/// The id of the release key the images of the tests are signed with.
pub const KEY_ID: &str = "0a1b2c3d";

/// An endpoint id of its own for device `n`.
pub fn id(n: u8) -> EndpointId {
    [n; 32]
}

/// The approval key of a phone, behind a face.
pub fn face_key(n: u8) -> SoftwareKey {
    SoftwareKey::from_seed([n; 32], Method::Face, Tier::Strong).unwrap()
}

pub fn computer_info() -> DeviceInfo {
    DeviceInfo::asker("Office computer", Platform::Macos)
}

pub fn phone_info(name: &str, key: &dyn DeviceKey) -> DeviceInfo {
    DeviceInfo::approver(name, Platform::Android, key)
}

/// A pairing of the computer with the phone at endpoint `phone` holding `key`, run to its end on `net`
/// with yes on both sides.
pub async fn pair(
    net: &Net,
    phone: EndpointId,
    name: &str,
    key: &SoftwareKey,
) -> (PairedPhone, PairedComputer) {
    let now = crate::now();
    let computer_ep = net.endpoint(COMPUTER, &[ALPN_PAIR]);
    let phone_ep = net.endpoint(phone, &[]);
    let pairing = ComputerPairing::new(COMPUTER, computer_info(), vec![], None, now).unwrap();
    let qr = QrPayload::parse(&pairing.qr().text()).unwrap();
    let (c, p) = tokio::join!(
        pairing.wait(&computer_ep, now),
        phone_pair(&phone_ep, &qr, phone_info(name, key), now)
    );
    let (c, p) = (c.unwrap(), p.unwrap());
    assert_eq!(c.code, p.code);
    let (c, p) = tokio::join!(c.confirm(true, now), p.confirm(key, true, now));
    (c.unwrap(), p.unwrap())
}

/// The desk of the computer for `phones`.
pub fn desk(phones: Vec<PairedPhone>) -> Desk {
    Desk::new(&device_id(&COMPUTER), "Office computer", phones)
}

/// The hash of the manifest of the tests.
pub fn manifest_sha256() -> String {
    hex(&sha256(b"a manifest"))
}

/// The lines of an image, signed with the key `key_id`, to be installed until `not_after`.
pub fn image_fields(key_id: &str, not_after: i64) -> Vec<(String, String)> {
    [
        ("image_slug", "example-v1".to_string()),
        ("version", "v1.2.0".to_string()),
        ("arch", "x86".to_string()),
        ("channel", "release".to_string()),
        ("floor", "v1.1.0".to_string()),
        ("manifest_sha256", manifest_sha256()),
        ("image_sig_key_id", key_id.to_string()),
        ("not_after", not_after.to_string()),
    ]
    .map(|(k, v)| (k.to_string(), v))
    .to_vec()
}

/// The first list of approvers, naming `phones`.
pub fn first_list(phones: &[&PairedPhone]) -> ApproverSet {
    let approvers: Vec<_> = phones
        .iter()
        .map(|p| p.record.approver(1_792_000_000))
        .collect();
    ApproverSet::parse(&approvers_document(1, None, &approvers)).unwrap()
}
