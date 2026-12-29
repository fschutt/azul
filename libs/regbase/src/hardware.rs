//! The second signature of a device, made by a key inside a chip (planning/architecture.md section
//! 5.3 "Registry: accounts, members, devices"; MIGRATION, the answer of 29 December about hardware
//! keys).
//!
//! The Secure Enclave of an iPhone, the TPM of a computer and the StrongBox of an Android phone can
//! make a key that never leaves the chip. Whoever copies all files of the device does not have it. Such
//! a chip signs with P-256 and with nothing post-quantum, so its signature stands BESIDE the signature
//! set of the device ([`crate::SignatureSet`]) and never replaces it.
//!
//! The rule, from the first day:
//!
//! | the row or the credential | the signature that came | the answer |
//! |---|---|---|
//! | names no hardware key | none | good |
//! | names one | a good one | good |
//! | names one | none | [`HardwareRefusal::Missing`] |
//! | names one | another key's, or over other bytes | [`HardwareRefusal::Wrong`] |
//! | names no hardware key | one | [`HardwareRefusal::NotNamed`] |
//!
//! A device has at most one hardware key: a claim or a request that names two is refused by its
//! decoder. This module checks a signature and talks to no chip.

use core::fmt;

use azul_crypto::compat::{
    es256_public_check, es256_verify, ES256_PUBLIC_LEN, ES256_SIGNATURE_LEN,
};

use crate::error::{BoundError, HardwareRefusal};

/// How a hardware key signs. A chip that can sign post-quantum one day becomes the second value.
///
/// Caller: [`HardwareKey`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum HardwareKind {
    /// ECDSA over P-256 with SHA-256: the one scheme all three chips have.
    P256,
}

impl HardwareKind {
    /// Every kind.
    pub const ALL: [HardwareKind; 1] = [HardwareKind::P256];

    /// The number of the kind in a document. A number is never given to another kind.
    pub const fn number(self) -> u8 {
        match self {
            HardwareKind::P256 => 1,
        }
    }

    /// The kind with this number, or `None`: a kind this build does not know cannot be checked, so
    /// its reader refuses the document.
    pub fn from_number(number: u64) -> Option<HardwareKind> {
        HardwareKind::ALL
            .into_iter()
            .find(|kind| u64::from(kind.number()) == number)
    }
}

/// Which chip holds the key. It is what the device said when it was enrolled, for the list of devices
/// a person looks at. No decision rests on it: a program can say it without having the chip.
///
/// Caller: [`HardwareKey`], the device list of an account.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum HardwareChip {
    /// The Secure Enclave of an iPhone, an iPad or a Mac.
    SecureEnclave,
    /// The Trusted Platform Module of a computer with Windows or Linux.
    Tpm,
    /// The StrongBox of an Android phone.
    StrongBox,
}

impl HardwareChip {
    /// Every chip.
    pub const ALL: [HardwareChip; 3] = [
        HardwareChip::SecureEnclave,
        HardwareChip::Tpm,
        HardwareChip::StrongBox,
    ];

    /// The number of the chip in a document. A number is never given to another chip.
    pub const fn number(self) -> u8 {
        match self {
            HardwareChip::SecureEnclave => 1,
            HardwareChip::Tpm => 2,
            HardwareChip::StrongBox => 3,
        }
    }

    /// The chip with this number, or `None`.
    pub fn from_number(number: u64) -> Option<HardwareChip> {
        HardwareChip::ALL
            .into_iter()
            .find(|chip| u64::from(chip.number()) == number)
    }
}

/// The public key a chip holds the secret of: how it signs, which chip, the key. Public data.
///
/// Caller: `CredentialClaims::hardware` of azlin-creds, the device row of azlin-registry, the
/// enrollment of a device.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct HardwareKey {
    kind: HardwareKind,
    chip: HardwareChip,
    public: [u8; HardwareKey::PUBLIC_LEN],
}

impl HardwareKey {
    /// The number of bytes of a public key: `0x04`, then the two coordinates of the point.
    pub const PUBLIC_LEN: usize = ES256_PUBLIC_LEN;

    /// The key with these public bytes.
    ///
    /// # Errors
    ///
    /// [`BoundError::WrongLength`] for another length than [`HardwareKey::PUBLIC_LEN`],
    /// [`BoundError::BadKey`] for bytes that are no point of the curve. The short form of a point is
    /// refused too, so one key has one form.
    ///
    /// Caller: the decoders of azlin-creds and azlin-wire, the enrollment of a device.
    pub fn new(
        kind: HardwareKind,
        chip: HardwareChip,
        public: &[u8],
    ) -> Result<HardwareKey, BoundError> {
        let public = <[u8; HardwareKey::PUBLIC_LEN]>::try_from(public).map_err(|_| {
            BoundError::WrongLength {
                what: "HardwareKey",
                len: public.len(),
                want: HardwareKey::PUBLIC_LEN,
            }
        })?;
        let usable = match kind {
            HardwareKind::P256 => es256_public_check(&public),
        };
        if !usable {
            return Err(BoundError::BadKey {
                what: "HardwareKey",
            });
        }
        Ok(HardwareKey { kind, chip, public })
    }

    /// How the key signs.
    pub fn kind(&self) -> HardwareKind {
        self.kind
    }

    /// Which chip holds it.
    pub fn chip(&self) -> HardwareChip {
        self.chip
    }

    /// The public key.
    pub fn public(&self) -> &[u8; HardwareKey::PUBLIC_LEN] {
        &self.public
    }
}

/// The kind, the chip and four bytes of the key.
impl fmt::Debug for HardwareKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "HardwareKey({:?} in {:?}, ", self.kind, self.chip)?;
        for byte in self.public.iter().skip(1).take(4) {
            write!(f, "{byte:02x}")?;
        }
        f.write_str("..)")
    }
}

/// The signature of a hardware key: the two numbers of the signature, 32 bytes each. A chip that gives
/// the DER form is asked by the device's code, which writes this one.
///
/// Caller: `KeyProof`, `HelloProof`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct HardwareSignature([u8; HardwareSignature::LEN]);

impl HardwareSignature {
    /// The number of bytes of a signature.
    pub const LEN: usize = ES256_SIGNATURE_LEN;

    /// The signature with these bytes.
    pub const fn from_bytes(bytes: [u8; HardwareSignature::LEN]) -> HardwareSignature {
        HardwareSignature(bytes)
    }

    /// The bytes.
    pub const fn as_bytes(&self) -> &[u8; HardwareSignature::LEN] {
        &self.0
    }
}

/// The length only.
impl fmt::Debug for HardwareSignature {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "HardwareSignature(len {})", self.0.len())
    }
}

/// Whether what came fits what is named (the table of the module). `preimage` is the SAME framed bytes
/// the device's signature set covers, so a signature for one connection, account or purpose is none
/// for another.
///
/// # Errors
///
/// [`HardwareRefusal`].
///
/// Caller: [`crate::proof`], azlin-creds' `verify_credential`.
pub fn check_hardware(
    named: Option<&HardwareKey>,
    came: Option<&HardwareSignature>,
    preimage: &[u8],
) -> Result<(), HardwareRefusal> {
    match (named, came) {
        (None, None) => Ok(()),
        (Some(_), None) => Err(HardwareRefusal::Missing),
        (None, Some(_)) => Err(HardwareRefusal::NotNamed),
        (Some(key), Some(signature)) => {
            let good = match key.kind {
                HardwareKind::P256 => es256_verify(&key.public, preimage, &signature.0),
            };
            if good {
                Ok(())
            } else {
                Err(HardwareRefusal::Wrong)
            }
        }
    }
}
