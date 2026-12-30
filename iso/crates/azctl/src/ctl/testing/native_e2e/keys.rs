//! The keys and credentials of one run.
//!
//! A credential of the test is a real one: an identity key certifies a credential key, and that key signs
//! who may do what, with the functions that a storage of ours uses. The nodes get the public half of the
//! identity key in their node.toml (`[native.anchors]`) and check everything against it. They have no switch
//! that lets a test in.
//!
//! The secret halves are made at the start of a run and are gone at its end. The nodes never see them.

use std::time::{SystemTime, UNIX_EPOCH};

use azlin_creds::{
    certify, AppPerms, AppScope, Certificate, CredentialIssuer, GrantClaims, Holder, Scope, Scopes,
    SeedSigner, Signer,
};
use azlin_keys::{ChainSeq, Entropy, OsEntropy};
use azlin_proto::node_toml::{AnchorKey, AnchorsToml, IdentityAnchor};
use azlin_proto::units::{Secs, UnixSecs};
use azlin_proto::Secret;
use azlin_regbase::{
    AccountId, AnchorSet, CredentialNonce, DeviceId, DocumentKey, FamilyId, KeyEpoch, KeyWindow,
    LeaderTime, MemberId, MetaGroupId, Place, PolicyEpoch, SpaceId,
};
use azlin_seams::{hash48, RestoreEpoch};
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;

use super::orders::{Device, KnownDevice, Signs};

/// The metadata group that owns the account of the test: a cluster of one group has the group 0.
const GROUP: MetaGroupId = MetaGroupId::new(0);

/// Which part of a credential is right, and which one is not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flaw {
    /// It is for this device and this space, and valid now.
    None,
    /// It ran out an hour ago.
    RanOut,
    /// The device holds another key than the one the credential was issued for.
    OtherKey,
    /// The device shows a proof that was made for another connection.
    OtherConnection,
}

/// The keys of one run: an account, and who signs its credentials.
pub struct Keys {
    signer: SeedSigner,
    certificate: Certificate,
    anchors: AnchorSet,
    account: AccountId,
    /// When the run began: the time since 1970.
    began: Secs,
}

/// What went wrong while a key or a credential was made. It says nothing about the storage.
fn fault(what: &'static str) -> impl Fn(&dyn std::fmt::Debug) -> String {
    move |why| format!("{what}: {why:?}")
}

/// How far the team log of the account had been read when a credential was given out. The account of the test has
/// no team log, so this names the entry with which one would begin.
fn first_place(account: &AccountId) -> Place {
    Place {
        seq: ChainSeq::MIN,
        hash: hash48("azctl test native, a team log", &[account.as_bytes()]),
        restores: RestoreEpoch::ZERO,
    }
}

fn at(since_1970: Secs) -> LeaderTime {
    LeaderTime::from_secs(since_1970.get())
}

impl Keys {
    /// Makes the keys of a run.
    ///
    /// # Errors
    /// The system gives no random bytes, or its clock stands before 1970.
    pub fn make() -> Result<Keys, String> {
        let rng = &mut OsEntropy;
        let began = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|e| format!("the clock of this computer: {e}"))?;
        let began = Secs::from_duration(began);
        let key = |e| fault("a key of the test")(&e);
        let identity = SeedSigner::generate(rng).map_err(key)?;
        let signer = SeedSigner::generate(rng).map_err(key)?;
        // from yesterday on: a credential that ran out was issued under the same certificate
        let from = at(began.saturating_sub(Secs::hours(24)));
        let certificate = certify(
            &identity,
            GROUP,
            KeyEpoch::new(1),
            signer.public(),
            from,
            at(began.saturating_add(Secs::hours(48))),
            rng,
        )
        .map_err(|e| fault("the certificate of the test")(&e))?;
        let window = KeyWindow {
            public: identity.public(),
            not_before: from,
            not_after: None,
            revoked_from: None,
        };
        let anchors = AnchorSet {
            identity: vec![(GROUP, window)],
            ..AnchorSet::empty()
        };
        let account = AccountId::generate(rng).map_err(|e| fault("an id")(&e))?;
        Ok(Keys {
            signer,
            certificate,
            anchors,
            account,
            began,
        })
    }

    /// What the nodes trust: the public half of the identity key.
    ///
    /// # Errors
    /// The key has a length that node.toml does not take.
    pub fn for_the_nodes(&self) -> Result<AnchorsToml, String> {
        let identity = self.anchors.identity.iter().map(|(group, window)| {
            Some(IdentityAnchor {
                group: group.get(),
                key: AnchorKey::new(window.public.to_bytes())?,
                from: UnixSecs::new(i64::try_from(window.not_before.as_secs()).ok()?),
                until: None,
            })
        });
        Ok(AnchorsToml {
            identity: identity
                .collect::<Option<_>>()
                .ok_or("node.toml does not take the identity key of the test")?,
            ..AnchorsToml::default()
        })
    }

    /// The id of the account, in hexadecimal digits.
    pub fn account(&self) -> String {
        self.account.to_string()
    }

    /// A new space of the account.
    ///
    /// # Errors
    /// The system gives no random bytes.
    pub fn space(&self) -> Result<SpaceId, String> {
        SpaceId::generate(&mut OsEntropy).map_err(|e| fault("an id")(&e))
    }

    /// The id of a node that does not exist, in the form in which dev.json has the others.
    ///
    /// # Errors
    /// The system gives no random bytes.
    pub fn another_node() -> Result<String, String> {
        let mut id = [0; 48];
        let filled = OsEntropy.fill(&mut id);
        filled.map_err(|e| fault("an id")(&e))?;
        Ok(hex::encode(id))
    }

    /// A new device of the account with a credential that lets it read and write `space`, and nothing else.
    ///
    /// # Errors
    /// The credential cannot be made.
    pub fn device(&self, space: SpaceId, flaw: Flaw) -> Result<Device, String> {
        let rng = &mut OsEntropy;
        let key = DocumentKey::generate(rng).map_err(|e| fault("a key of the test")(&e))?;
        let named = match flaw {
            Flaw::None | Flaw::RanOut | Flaw::OtherConnection => key.public().id(),
            Flaw::OtherKey => {
                let other = DocumentKey::generate(rng);
                let other = other.map_err(|e| fault("a key of the test")(&e))?;
                other.public().id()
            }
        };
        let (issued_at, expires_at) = match flaw {
            Flaw::None | Flaw::OtherKey | Flaw::OtherConnection => {
                (self.began, self.began.saturating_add(Secs::hours(6)))
            }
            Flaw::RanOut => (
                self.began.saturating_sub(Secs::hours(2)),
                self.began.saturating_sub(Secs::hours(1)),
            ),
        };
        let id = |e| fault("an id")(&e);
        let device = DeviceId::generate(rng).map_err(id)?;
        let member = MemberId::generate(rng).map_err(id)?;
        let write = AppPerms::READ.union(AppPerms::WRITE);
        let scope = Scope::App(AppScope {
            space,
            perms: write,
        });
        let grant = GrantClaims {
            account: self.account,
            member,
            device: Some(device),
            holder: Holder::Key(named),
            family: Some(FamilyId::generate(rng).map_err(id)?),
            policy_epoch: PolicyEpoch::new(1),
            scopes: Some(Scopes::new(vec![scope]).map_err(|e| fault("the scope")(&e))?),
            issued_at: at(issued_at),
            expires_at: at(expires_at),
            nonce: CredentialNonce::generate(rng).map_err(id)?,
            sso: None,
            hardware: None,
            place: first_place(&self.account),
        };
        let issuer = CredentialIssuer::new(
            &self.signer,
            self.certificate.clone(),
            &self.anchors,
            at(issued_at),
            rng,
        )
        .map_err(|e| fault("the issuer of the test")(&e))?;
        let credential = issuer
            .issue(grant, rng)
            .map_err(|e| fault("the credential")(&e))?;
        let bytes = credential
            .encode()
            .map_err(|e| fault("the credential")(&e))?;
        Ok(Device {
            credential: Secret::new(BASE64.encode(bytes)),
            account: self.account(),
            who: KnownDevice {
                member: member.to_string(),
                device: device.to_string(),
                public: BASE64.encode(key.public().to_bytes()),
            },
            seed: Secret::new(BASE64.encode(key.secret().as_slice())),
            signs: match flaw {
                Flaw::None | Flaw::RanOut | Flaw::OtherKey => Signs::ThisConnection,
                Flaw::OtherConnection => Signs::AnotherConnection,
            },
        })
    }
}
