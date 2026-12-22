//! Pairing in person: the computer's side ([`MacPairing`], then [`MacCheck`]) and the phone's
//! ([`phone_pair`], then [`PhoneCheck`]).
//!
//! The computer listens for the first phone that proves it knows the QR code's secret; until
//! the code expires it lets strangers try, but stops after [`crate::MAX_FAILED_PROOFS`] wrong
//! ones. Both screens then show the check code. The owner compares them and says yes on both
//! devices: on the phone that is a signature by its approval key (a biometric prompt), on the
//! computer a click. Each side ends with the other's record and the pair key.

use std::net::SocketAddr;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::time::{timeout_at, Instant};
use x25519_dalek_v2::{x25519, X25519_BASEPOINT_BYTES};

use crate::device::{device_id, device_id_of, DeviceInfo, DeviceKey, DeviceRecord};
use crate::qr::QrPayload;
use crate::transcript::{
    accept_message, check_code, confirm_tag, pair_key, Parts, Role, Transcript,
};
use crate::transport::{
    expect_alpn, id_hex, recv_by, Channel, Dialer, EndpointId, Listener, PeerAddr,
};
use crate::wire::{decode, encode, PairFrame, VERSION};
use crate::{
    deadline_in, PairError, Secret32, ALPN_PAIR, CONNECT_SECS, MAX_FAILED_PROOFS, QR_TTL_SECS,
};

/// How long one step of a handshake may take: a peer that connects and goes quiet must not
/// hold the computer until the code expires.
const STEP_SECS: u64 = 30;

/// The computer's record of a paired phone, with the key the two share. The computer keeps it
/// in its keychain; its endpoint id is the only peer the approval endpoint lets in for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairedPhone {
    pub record: DeviceRecord,
    pub pair_key: Secret32,
}

/// The phone's record of a paired computer, with the key the two share: what the phone app
/// keeps, and dials when it opens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairedComputer {
    /// The computer's device id (a request names it as `requester`).
    pub device_id: String,
    pub info: DeviceInfo,
    /// Its endpoint id in hex.
    pub endpoint_id: String,
    /// The direct addresses and the relay of its QR code: where to try when discovery finds
    /// nothing.
    pub addrs: Vec<String>,
    pub relay: Option<String>,
    pub paired_at: i64,
    /// This phone's own device id, as the computer knows it.
    pub my_device_id: String,
    pub pair_key: Secret32,
}

impl PairedComputer {
    /// Where to dial the computer.
    pub fn peer(&self) -> Option<PeerAddr> {
        Some(PeerAddr {
            id: crate::transport::id_from_hex(&self.endpoint_id)?,
            addrs: self.addrs.iter().filter_map(|a| a.parse().ok()).collect(),
            relay: self.relay.clone(),
        })
    }
}

/// The step deadline: [`STEP_SECS`] from now, never past `deadline`.
fn step(deadline: Instant) -> Instant {
    deadline.min(Instant::now() + Duration::from_secs(STEP_SECS))
}

/// The X25519 key agreement; refused when the peer's key is a low-order point (the shared
/// secret would be zero, known to anyone).
fn agree(secret: &Secret32, peer: &[u8; 32]) -> Result<Secret32, PairError> {
    let shared = x25519(*secret.as_bytes(), *peer);
    if shared == [0u8; 32] {
        return Err(PairError::Protocol("a weak key-agreement key".into()));
    }
    Ok(Secret32::from_bytes(shared))
}

fn eph_of(bytes: &[u8]) -> Result<[u8; 32], PairError> {
    bytes
        .try_into()
        .map_err(|_| PairError::Protocol("a key-agreement key is 32 bytes".into()))
}

async fn send(ch: &mut dyn Channel, f: &PairFrame) -> Result<(), PairError> {
    ch.send(&encode(f)?).await
}

async fn recv(ch: &mut dyn Channel, by: Instant) -> Result<PairFrame, PairError> {
    decode(&recv_by(ch, by).await?)
}

/// Tells the peer why the pairing stopped, then closes.
async fn abort(ch: &mut dyn Channel, reason: &str) {
    let _ = send(
        ch,
        &PairFrame::Abort {
            reason: reason.to_string(),
        },
    )
    .await;
    ch.close().await;
}

/// The computer's side before a phone has proven the secret.
pub struct MacPairing {
    qr: QrPayload,
    info: DeviceInfo,
    failed: u32,
}

impl MacPairing {
    /// A pairing of the computer `endpoint_id` described by `info`, reachable at `addrs` (and
    /// `relay`): a fresh secret, a code valid for [`QR_TTL_SECS`] from `now`.
    pub fn new(
        endpoint_id: EndpointId,
        info: DeviceInfo,
        addrs: Vec<SocketAddr>,
        relay: Option<String>,
        now: i64,
    ) -> Result<MacPairing, PairError> {
        info.check(false)?;
        Ok(MacPairing {
            qr: QrPayload {
                endpoint_id,
                secret: Secret32::random(),
                expires: now + QR_TTL_SECS.to_i64(),
                addrs,
                relay,
            },
            info,
            failed: 0,
        })
    }

    /// The code to show.
    pub fn qr(&self) -> &QrPayload {
        &self.qr
    }

    /// Waits on `listener` for the first phone that proves the secret, until the code expires
    /// (`now` is the time of the call). Its check code comes back to be compared.
    pub async fn wait(mut self, listener: &dyn Listener, now: i64) -> Result<MacCheck, PairError> {
        if now >= self.qr.expires {
            return Err(PairError::Expired);
        }
        let deadline = deadline_in(self.qr.expires - now);
        loop {
            let ch = match timeout_at(deadline, listener.accept()).await {
                Err(_) => return Err(PairError::Expired),
                Ok(None) => return Err(PairError::Closed),
                Ok(Some(ch)) => ch,
            };
            match self.handshake(ch, deadline).await {
                Ok(check) => return Ok(check),
                Err(PairError::Timeout) if Instant::now() >= deadline => {
                    return Err(PairError::Expired)
                }
                Err(_) => {
                    self.failed += 1;
                    if self.failed >= MAX_FAILED_PROOFS {
                        return Err(PairError::TooManyAttempts);
                    }
                }
            }
        }
    }

    async fn handshake(
        &self,
        mut ch: Box<dyn Channel>,
        deadline: Instant,
    ) -> Result<MacCheck, PairError> {
        if let Err(e) = expect_alpn(ch.as_ref(), ALPN_PAIR) {
            ch.close().await;
            return Err(e);
        }
        let (v, eph, phone) = match recv(ch.as_mut(), step(deadline)).await? {
            PairFrame::Hello { v, eph, device } => (v, eph, device),
            _ => {
                abort(ch.as_mut(), "a pairing starts with hello").await;
                return Err(PairError::Protocol("a pairing starts with hello".into()));
            }
        };
        if v != VERSION {
            abort(ch.as_mut(), "another version of the pairing").await;
            return Err(PairError::Protocol(format!("pairing version {v}")));
        }
        if let Err(e) = phone.check(true) {
            abort(ch.as_mut(), &e.to_string()).await;
            return Err(e);
        }
        let phone_eph = eph_of(&eph)?;
        let mac_secret = Secret32::random();
        let mac_eph = x25519(*mac_secret.as_bytes(), X25519_BASEPOINT_BYTES);
        send(
            ch.as_mut(),
            &PairFrame::Challenge {
                eph: mac_eph.to_vec(),
                device: self.info.clone(),
            },
        )
        .await?;
        let phone_endpoint = ch.peer();
        let t = Transcript::new(&Parts {
            expires: self.qr.expires,
            mac: &self.qr.endpoint_id,
            phone: &phone_endpoint,
            mac_eph: &mac_eph,
            phone_eph: &phone_eph,
            mac_info: &self.info,
            phone_info: &phone,
        });
        let tag = match recv(ch.as_mut(), step(deadline)).await? {
            PairFrame::Proof { tag } => tag,
            _ => {
                abort(ch.as_mut(), "a proof was expected").await;
                return Err(PairError::Protocol("a proof was expected".into()));
            }
        };
        if !azlin_proto::ct_eq(&tag, &confirm_tag(&self.qr.secret, Role::Phone, &t)) {
            abort(
                ch.as_mut(),
                "the proof does not match this pairing's secret",
            )
            .await;
            return Err(PairError::WrongSecret);
        }
        send(
            ch.as_mut(),
            &PairFrame::Proof {
                tag: confirm_tag(&self.qr.secret, Role::Mac, &t).to_vec(),
            },
        )
        .await?;
        let shared = agree(&mac_secret, &phone_eph)?;
        Ok(MacCheck {
            code: check_code(&self.qr.secret, &t),
            phone,
            phone_endpoint,
            ch,
            t,
            secret: self.qr.secret.clone(),
            shared,
            deadline,
        })
    }
}

/// The computer's side once a phone proved the secret: the check code to show.
pub struct MacCheck {
    /// The 6 digits both screens show.
    pub code: String,
    /// What the phone says about itself.
    pub phone: DeviceInfo,
    /// The phone's endpoint id, as the connection proved it.
    pub phone_endpoint: EndpointId,
    ch: Box<dyn Channel>,
    t: Transcript,
    secret: Secret32,
    shared: Secret32,
    /// The code's expiry on tokio's clock.
    deadline: Instant,
}

impl MacCheck {
    /// The phone's device id.
    pub fn device_id(&self) -> String {
        device_id_of(&self.phone, &self.phone_endpoint)
    }

    /// The owner compared the digits (`same`). On yes, waits for the phone's signed
    /// acceptance, checks it and finishes; `now` dates the record.
    pub async fn confirm(mut self, same: bool, now: i64) -> Result<PairedPhone, PairError> {
        if !same {
            abort(self.ch.as_mut(), "the digits differ on the computer").await;
            return Err(PairError::RefusedHere);
        }
        let sig = match recv(self.ch.as_mut(), self.deadline).await {
            Ok(PairFrame::Accept { sig }) => sig,
            Ok(PairFrame::Reject { .. }) => {
                self.ch.close().await;
                return Err(PairError::RefusedOnPhone);
            }
            Ok(_) => {
                abort(self.ch.as_mut(), "an acceptance was expected").await;
                return Err(PairError::Protocol("an acceptance was expected".into()));
            }
            Err(PairError::Timeout) => {
                abort(self.ch.as_mut(), "the pairing code expired").await;
                return Err(PairError::Expired);
            }
            Err(e) => return Err(e),
        };
        let msg = accept_message(&self.t, &self.code);
        if !azlin_proto::approval::p256_verify(&self.phone.approval_public, &msg, &sig) {
            abort(
                self.ch.as_mut(),
                "the acceptance is not signed by the approval key",
            )
            .await;
            return Err(PairError::BadSignature);
        }
        send(self.ch.as_mut(), &PairFrame::Done).await?;
        self.ch.close().await;
        Ok(PairedPhone {
            record: DeviceRecord {
                device_id: self.device_id(),
                info: self.phone.clone(),
                endpoint_id: id_hex(&self.phone_endpoint),
                paired_at: azlin_proto::units::UnixSecs::new(now),
            },
            pair_key: pair_key(&self.secret, self.shared.as_bytes(), &self.t),
        })
    }
}

/// The phone's side: dials the computer of `qr` and proves the secret, describing itself as
/// `me` (its approval key's public half included). The check code comes back to be shown.
pub async fn phone_pair(
    dialer: &dyn Dialer,
    qr: &QrPayload,
    me: DeviceInfo,
    now: i64,
) -> Result<PhoneCheck, PairError> {
    qr.check_fresh(azlin_proto::units::UnixSecs::new(now))?;
    me.check(true)?;
    let deadline = deadline_in(qr.expires - now);
    let connect_by = deadline.min(Instant::now() + CONNECT_SECS.to_duration());
    let mut ch = timeout_at(connect_by, dialer.dial(&qr.peer(), ALPN_PAIR))
        .await
        .map_err(|_| PairError::Unreachable("no answer from the computer".into()))??;
    expect_alpn(ch.as_ref(), ALPN_PAIR)?;
    if ch.peer() != qr.endpoint_id {
        ch.close().await;
        return Err(PairError::WrongPeer {
            expected: id_hex(&qr.endpoint_id),
            found: id_hex(&ch.peer()),
        });
    }
    let my_secret = Secret32::random();
    let my_eph = x25519(*my_secret.as_bytes(), X25519_BASEPOINT_BYTES);
    send(
        ch.as_mut(),
        &PairFrame::Hello {
            v: VERSION,
            eph: my_eph.to_vec(),
            device: me.clone(),
        },
    )
    .await?;
    let (mac_eph, computer) = match recv(ch.as_mut(), step(deadline)).await? {
        PairFrame::Challenge { eph, device } => (eph_of(&eph)?, device),
        PairFrame::Abort { reason } => return Err(PairError::Protocol(reason)),
        _ => return Err(PairError::Protocol("a challenge was expected".into())),
    };
    computer.check(false)?;
    let my_endpoint = dialer.id();
    let t = Transcript::new(&Parts {
        expires: qr.expires,
        mac: &qr.endpoint_id,
        phone: &my_endpoint,
        mac_eph: &mac_eph,
        phone_eph: &my_eph,
        mac_info: &computer,
        phone_info: &me,
    });
    send(
        ch.as_mut(),
        &PairFrame::Proof {
            tag: confirm_tag(&qr.secret, Role::Phone, &t).to_vec(),
        },
    )
    .await?;
    match recv(ch.as_mut(), step(deadline)).await? {
        PairFrame::Proof { tag }
            if azlin_proto::ct_eq(&tag, &confirm_tag(&qr.secret, Role::Mac, &t)) => {}
        PairFrame::Proof { .. } | PairFrame::Abort { .. } => {
            ch.close().await;
            return Err(PairError::WrongSecret);
        }
        _ => return Err(PairError::Protocol("a proof was expected".into())),
    }
    let shared = agree(&my_secret, &mac_eph)?;
    Ok(PhoneCheck {
        code: check_code(&qr.secret, &t),
        computer,
        qr: qr.clone(),
        me,
        ch,
        t,
        shared,
        deadline,
    })
}

/// The phone's side once both proved the secret: the check code to show.
pub struct PhoneCheck {
    /// The 6 digits both screens show.
    pub code: String,
    /// What the computer says about itself.
    pub computer: DeviceInfo,
    qr: QrPayload,
    me: DeviceInfo,
    ch: Box<dyn Channel>,
    t: Transcript,
    shared: Secret32,
    deadline: Instant,
}

impl PhoneCheck {
    /// The owner compared the digits (`same`). On yes the approval key signs the acceptance
    /// (its biometric prompt), and the computer's confirmation finishes the pairing.
    pub async fn confirm(
        mut self,
        key: &dyn DeviceKey,
        same: bool,
        now: i64,
    ) -> Result<PairedComputer, PairError> {
        if !same {
            let _ = send(
                self.ch.as_mut(),
                &PairFrame::Reject {
                    reason: "the digits differ on the phone".into(),
                },
            )
            .await;
            self.ch.close().await;
            return Err(PairError::RefusedHere);
        }
        if key.public_key() != self.me.approval_public {
            return Err(PairError::Key(
                "this is not the key the pairing named".into(),
            ));
        }
        let reason = format!("Pair with {}", self.computer.name);
        let sig = key
            .sign(&accept_message(&self.t, &self.code), &reason)
            .await?;
        // the computer may have said no while the owner looked at the phone: its refusal is
        // still to be read even when the acceptance can no longer be sent
        let sent = send(self.ch.as_mut(), &PairFrame::Accept { sig }).await;
        match recv(self.ch.as_mut(), self.deadline).await {
            Ok(PairFrame::Done) => {}
            Ok(PairFrame::Abort { .. }) => return Err(PairError::RefusedOnComputer),
            Ok(_) => return Err(PairError::Protocol("done was expected".into())),
            Err(e) => {
                return Err(match (sent, e) {
                    (Err(s), _) => s,
                    (Ok(()), PairError::Timeout) => PairError::Expired,
                    (Ok(()), e) => e,
                })
            }
        }
        self.ch.close().await;
        Ok(PairedComputer {
            device_id: device_id_of(&self.computer, &self.qr.endpoint_id),
            info: self.computer.clone(),
            endpoint_id: id_hex(&self.qr.endpoint_id),
            addrs: self.qr.addrs.iter().map(|a| a.to_string()).collect(),
            relay: self.qr.relay.clone(),
            paired_at: now,
            my_device_id: device_id(&self.me.approval_public),
            pair_key: pair_key(&self.qr.secret, self.shared.as_bytes(), &self.t),
        })
    }
}
