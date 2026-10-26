//! What the pairing and approval tests share: keys, devices, a paired couple on the in-memory
//! network, a release manifest and its approver list.

use azlin_proto::image::{Artifact, Channel, CoveredProfile, ImageManifest, FORMAT};

use crate::approve::Desk;
use crate::device::{DeviceInfo, DeviceKey, Method, Platform, SoftwareKey, Tier};
use crate::pair::{phone_pair, MacPairing, PairedComputer, PairedPhone};
use crate::transport::memory::Net;
use crate::transport::EndpointId;
use crate::{QrPayload, ALPN_PAIR};

/// The computer's endpoint id in every test.
pub const MAC: EndpointId = [1; 32];

/// An endpoint id of its own for test device `n`.
pub fn id(n: u8) -> EndpointId {
    [n; 32]
}

/// A phone's approval key behind Face ID.
pub fn face_key(n: u8) -> SoftwareKey {
    SoftwareKey::from_seed([n; 32], Method::Face, Tier::Strong).unwrap()
}

pub fn mac_info() -> DeviceInfo {
    DeviceInfo::asker("MacBook Pro (office)", Platform::Macos)
}

pub fn phone_info(name: &str, key: &dyn DeviceKey) -> DeviceInfo {
    DeviceInfo::approver(name, Platform::Ios, key)
}

/// A pairing of the computer with the phone at endpoint `phone` holding `key`, run to its end
/// on `net` with both owners saying yes.
pub async fn pair(
    net: &Net,
    phone: EndpointId,
    name: &str,
    key: &SoftwareKey,
) -> (PairedPhone, PairedComputer) {
    let now = crate::now();
    let mac_ep = net.endpoint(MAC, &[ALPN_PAIR]);
    let phone_ep = net.endpoint(phone, &[]);
    let pairing = MacPairing::new(MAC, mac_info(), vec![], None, now).unwrap();
    let qr = QrPayload::parse(&pairing.qr().text()).unwrap();
    let (m, p) = tokio::join!(
        pairing.wait(&mac_ep, now),
        phone_pair(&phone_ep, &qr, phone_info(name, key), now)
    );
    let (m, p) = (m.unwrap(), p.unwrap());
    assert_eq!(m.code, p.code);
    let (m, p) = tokio::join!(m.confirm(true, now), p.confirm(key, true, now));
    (m.unwrap(), p.unwrap())
}

/// The computer's desk for `phones`.
pub fn desk(phones: Vec<PairedPhone>) -> Desk {
    Desk::new(
        &crate::device::device_id(&MAC),
        "MacBook Pro (office)",
        phones,
    )
}

/// A release manifest as the nodes check it.
pub fn manifest() -> ImageManifest {
    ImageManifest {
        format: FORMAT.into(),
        image_slug: "generic-x86-v1".into(),
        version: "v1.2.0".into(),
        arch: "x86".into(),
        cpu_baseline: "v1".into(),
        commit: "c0ffee".into(),
        source_date_epoch: 1,
        inputs: Default::default(),
        channel: Channel::Release,
        approvers_min: 1,
        floor: Some("v1.1.0".into()),
        min_from: Some("v1.0.0".into()),
        drivers: vec![],
        firmware: vec![],
        profiles: vec![CoveredProfile {
            slug: "qemu-x86-v1-virtio".into(),
            devices_sha256: "0".repeat(64),
        }],
        artifacts: vec![Artifact::of("kernel", b"kernel")],
    }
}

/// The image fields of an activation of `m`, signed with key `kid`, installable until
/// `not_after`.
pub fn image_fields(m: &ImageManifest, kid: &str, not_after: i64) -> Vec<(String, String)> {
    vec![
        ("image_slug".into(), m.image_slug.clone()),
        ("version".into(), m.version.clone()),
        ("arch".into(), m.arch.clone()),
        ("channel".into(), m.channel.as_str().to_string()),
        ("floor".into(), m.floor.clone().unwrap_or_default()),
        (
            "manifest_sha256".into(),
            ImageManifest::sha256_of(&m.to_bytes()),
        ),
        ("image_sig_key_id".into(), kid.to_string()),
        ("not_after".into(), not_after.to_string()),
    ]
}

/// The genesis approver list naming `phones` (device id, key), signed by two release keys, and
/// those keys' public halves.
pub fn genesis(phones: &[(&str, &SoftwareKey)]) -> (azlin_proto::approval::ListRow, Vec<String>) {
    use azlin_proto::approval::{sign_approvers_release, ListRow, APPROVERS_FORMAT};
    let release = |n: u8| {
        let k = ed25519_dalek::SigningKey::from_bytes(&[n; 32]);
        let p = azlin_proto::b64(k.verifying_key().as_bytes());
        (k, p)
    };
    let (cur, cur_pk) = release(31);
    let (next, next_pk) = release(32);
    let mut doc = format!("{APPROVERS_FORMAT}\nseq=1\nprev_sha256=none\n");
    for (dev, key) in phones {
        doc.push_str(&format!(
            "approver={dev} p256-ecdsa {} 1792000000 a phone\n",
            azlin_proto::b64(&key.public_key())
        ));
    }
    let sigs = format!(
        "{}{}",
        sign_approvers_release(&cur, &doc),
        sign_approvers_release(&next, &doc)
    );
    (ListRow { seq: 1, doc, sigs }, vec![cur_pk, next_pk])
}
