//! For whom the client speaks.

use std::{
    fmt,
    sync::{Arc, Mutex},
};

use azlin_regbase::{Exporter, HelloProof};
use azlin_wire::{
    ids::HardwareSignature,
    values::{CredentialBytes, PublicKey, Signatures},
    verbs::{Hardware, HelloBody, Proof},
};

use crate::turns::held;

/// The person and the device, as the program knows them. The keys stay with the program: in the
/// keychain of the system, for example.
///
/// [`Account::hello`] runs on a thread that may wait for a keychain or a person. A stop of the client
/// waits until it returns.
pub trait Account: Send + Sync {
    /// What [`Account::hello`] would need now. It answers at once and asks nobody.
    ///
    /// The watch of the servers runs all day ([`Client::watch`](crate::Client::watch)) and goes by it, so that it never makes a
    /// person open a keychain.
    fn hello_needs(&self) -> HelloNeeds;

    /// Who this device is. It is asked once for each new connection. The exporter belongs to that
    /// connection alone, so a signature over it is worth nothing on another one.
    ///
    /// # Errors
    ///
    /// There is no credential, or the key cannot be used now.
    fn hello(&self, exporter: &Exporter) -> Result<Introduction, NoCredential>;
}

/// What [`Account::hello`] needs to answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HelloNeeds {
    /// Nothing more: the credential and the key are in memory, and it answers at once.
    Nothing,
    /// A person. The keychain is locked, or he touches a key for each signature. Also while he is being asked already.
    APerson,
}

/// What a device says about itself on a new connection.
#[derive(Clone, Debug)]
pub struct Introduction {
    /// The credential as the storage gave it, with the certificate of the key that signed it
    /// (`azlin_creds::Credential::encode`).
    pub credential: CredentialBytes,
    pub holder: Holder,
}

/// Who holds a credential.
#[derive(Clone, Debug)]
pub enum Holder {
    /// The device or the app whose key the credential names, with its signature over the exporter
    /// (`azlin_regbase::sign_hello_proof`).
    Key(HelloProof),
    /// Whoever has the link. A link names no key.
    Link,
}

impl Introduction {
    /// The body of the `hello`. None when a part is longer than a node would read.
    pub(crate) fn into_body(self) -> Option<HelloBody> {
        let proof = match self.holder {
            Holder::Link => Proof::None,
            Holder::Key(HelloProof {
                public,
                signature,
                hardware,
            }) => {
                let public = PublicKey::new(public.to_bytes())?;
                let signatures = Signatures::new(signature.as_bytes().to_vec())?;
                match hardware {
                    None => Proof::Key { public, signatures },
                    Some(chip) => Proof::KeyAndHardware {
                        public,
                        signatures,
                        hardware: Hardware::P256 {
                            signature: HardwareSignature::from_bytes(*chip.as_bytes()),
                        },
                    },
                }
            }
        };
        Some(HelloBody {
            credential: self.credential,
            proof,
        })
    }
}

/// What a device says about itself on the connection with this exporter, with a credential that nobody here has checked yet.
pub(crate) type Says = Arc<dyn Fn(&Exporter) -> Result<Introduction, NoCredential> + Send + Sync>;

/// The program could not say who it is, for example because the keychain is locked. The client asks
/// again with the next question.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NoCredential;

impl fmt::Display for NoCredential {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str("this device cannot say who it is now")
    }
}

impl std::error::Error for NoCredential {}

/// The account of a client. Empty: the client is a stranger, and a node answers him with the state
/// of its health and the list of the seeds only.
pub(crate) struct Speaker {
    account: Mutex<Option<Arc<dyn Account>>>,
    /// The credential of the last `hello`. It holds the certificate of the key with which the metadata
    /// group signs.
    credential: Mutex<Option<CredentialBytes>>,
}

impl Speaker {
    pub(crate) const fn nobody() -> Speaker {
        Speaker {
            account: Mutex::new(None),
            credential: Mutex::new(None),
        }
    }

    pub(crate) fn set(&self, account: Option<Arc<dyn Account>>) {
        *held(&self.account) = account;
        // Another person may live in another group.
        *held(&self.credential) = None;
    }

    pub(crate) fn now(&self) -> Option<Arc<dyn Account>> {
        held(&self.account).clone()
    }

    pub(crate) fn has_shown(&self, credential: &CredentialBytes) {
        *held(&self.credential) = Some(credential.clone());
    }

    pub(crate) fn credential(&self) -> Option<CredentialBytes> {
        held(&self.credential).clone()
    }
}
