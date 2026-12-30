//! People and what they hold: devices, a paper with a code, cards of contacts, passkeys. All keys are real
//! ones, made from a number.

use azlin_keys::member::KeyBundle;
use azlin_keys::strong::recovery::{
    combine, split, ContactShare, ContactsSecret, StrongCode, WayForm, WayKeys as OpenedWay,
    WayOwner,
};
use azlin_keys::strong::{sign_of, StrongKeys, STRONG_SUITE};
use azlin_keys::SeededEntropy;
use azlin_regbase::{
    new_key_suite, CosignedBy, PasskeyDocument, PasskeyId, PasskeyProof, PasskeySignature,
    SealPublic, SignerPublic, StrongColumns, Way,
};
use azlin_seams::{sign_set, AccountId, DeviceId, Entropy, Hash48, MemberId};
use azlin_teamlog::{PasskeyKey, PasskeyParty, PublicKeys, WayKeys};
use azul_crypto::compat::{es256_signature_to_der, sha256, Es256Key};
use azul_crypto::sig::{sig_keygen, SigningKeys};
use azul_crypto::{Policy, Rng, RngError};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;

use crate::Fault;

/// The random bytes of one story, made from a number.
pub struct Dice(SeededEntropy);

impl Dice {
    /// The bytes that belong to this number.
    #[must_use]
    pub fn new(number: u64) -> Dice {
        Dice(SeededEntropy::from_u64(number))
    }

    /// The source, for the functions that make ids and keys.
    pub fn entropy(&mut self) -> &mut dyn Entropy {
        &mut self.0
    }
}

impl Rng for Dice {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), RngError> {
        self.0.fill(out).map_err(|_| RngError)
    }
}

/// Somebody or something with a key that signs.
pub trait HasKey {
    /// The key.
    fn key(&self) -> &SigningKeys;

    /// The signatures over these bytes.
    fn sign(&self, bytes: &[u8], dice: &mut Dice) -> Result<Vec<u8>, Fault> {
        sign_set(&Policy::strongest(), self.key(), bytes, dice).map_err(Fault::at("signing"))
    }
}

/// Somebody whom the log of an account knows: a device, or a way back in.
pub trait Signs: HasKey {
    /// Under which name the log knows the key.
    fn by(&self) -> CosignedBy;
}

/// A key that belongs to nobody in the account. Example: the one with which the operator of the storage
/// signs what somebody has paid for.
pub struct Service {
    /// The public half.
    pub public: SignerPublic,
    sign: SigningKeys,
}

impl Service {
    /// Draws one.
    pub fn draw(dice: &mut Dice) -> Result<Service, Fault> {
        let suite = new_key_suite();
        let (public, sign) = sig_keygen(suite, dice).map_err(Fault::at("a key of a service"))?;
        let public = SignerPublic::new(suite, &public.to_bytes())
            .map_err(Fault::at("a key of a service"))?;
        Ok(Service { public, sign })
    }
}

impl HasKey for Service {
    fn key(&self) -> &SigningKeys {
        &self.sign
    }
}

/// A key of a person or of a device.
pub struct Keys {
    /// The seeds.
    pub bundle: KeyBundle,
    /// The public half, as an entry names it.
    pub public: PublicKeys,
}

impl Keys {
    /// Draws one.
    pub fn draw(dice: &mut Dice) -> Result<Keys, Fault> {
        let bundle = KeyBundle::generate(dice.entropy()).map_err(Fault::at("drawing a key"))?;
        let strong = StrongKeys::from_bundle(&bundle).map_err(Fault::at("a key of suite 3"))?;
        let public = strong
            .public()
            .map_err(Fault::at("the public half of a key"))?;
        let columns = StrongColumns::from_bytes(&public.to_bytes())
            .map_err(Fault::at("a key as the log has it"))?;
        let public =
            PublicKeys::from_columns(columns).map_err(Fault::at("a key as the log has it"))?;
        Ok(Keys { bundle, public })
    }
}

/// A laptop or a phone.
pub struct Device {
    /// Its id.
    pub id: DeviceId,
    /// Whose it is.
    pub of: MemberId,
    /// Its keys.
    pub keys: Keys,
    sign: SigningKeys,
}

impl Device {
    /// A new one, which no log knows yet.
    pub fn draw(of: MemberId, dice: &mut Dice) -> Result<Device, Fault> {
        let id = DeviceId::generate(dice.entropy()).map_err(Fault::at("the id of a device"))?;
        let keys = Keys::draw(dice)?;
        let sign =
            sign_of(&keys.bundle.signer()).map_err(Fault::at("the signing key of a device"))?;
        Ok(Device { id, of, keys, sign })
    }
}

impl HasKey for Device {
    fn key(&self) -> &SigningKeys {
        &self.sign
    }
}

impl Signs for Device {
    fn by(&self) -> CosignedBy {
        CosignedBy::Device { device: self.id }
    }
}

/// The keys that come out of a way back in, on the computer into which somebody has typed the code or read the
/// cards.
pub struct OpenWay {
    member: MemberId,
    way: Way,
    keys: OpenedWay,
}

impl OpenWay {
    /// What an entry `recovery_set` names for this way.
    pub fn public(&self) -> Result<WayKeys, Fault> {
        let public = self
            .keys
            .public()
            .map_err(Fault::at("the public half of a way"))?;
        let sign = SignerPublic::new(STRONG_SUITE, &public.sign.to_bytes())
            .map_err(Fault::at("the signing key of a way"))?;
        let seal = SealPublic::new(STRONG_SUITE, public.seal.bytes)
            .map_err(Fault::at("the sealing key of a way"))?;
        Ok(WayKeys { sign, seal })
    }

    /// Which way.
    #[must_use]
    pub const fn way(&self) -> Way {
        self.way
    }
}

impl HasKey for OpenWay {
    fn key(&self) -> &SigningKeys {
        self.keys.signing_keys()
    }
}

impl Signs for OpenWay {
    fn by(&self) -> CosignedBy {
        CosignedBy::Recovery {
            member: self.member,
            way: self.way,
        }
    }
}

/// The paper: the code as text, and whose account it opens.
pub struct Paper {
    owner: WayOwner,
    text: String,
}

impl Paper {
    /// Prints a new one.
    pub fn print(account: AccountId, member: MemberId, dice: &mut Dice) -> Result<Paper, Fault> {
        let code = StrongCode::generate(dice.entropy()).map_err(Fault::at("drawing a code"))?;
        let owner = WayOwner { account, member };
        let text = code.to_text().to_string();
        Ok(Paper { owner, text })
    }

    /// Types the code into a computer.
    pub fn typed(&self) -> Result<OpenWay, Fault> {
        let code = StrongCode::parse(&self.text).map_err(Fault::at("reading the code"))?;
        let policy = Policy::strongest();
        let keys = OpenedWay::of_code(&policy, &code, &self.owner, WayForm::ForTests)
            .map_err(Fault::at("the keys of the paper"))?;
        Ok(OpenWay {
            member: self.owner.member,
            way: Way::Code,
            keys,
        })
    }
}

/// The card that one contact keeps.
pub struct Card {
    owner: WayOwner,
    text: String,
}

/// Three cards. Two of them open the way of the contacts.
pub fn cards(
    account: AccountId,
    member: MemberId,
    dice: &mut Dice,
) -> Result<([Card; 3], OpenWay), Fault> {
    let owner = WayOwner { account, member };
    let secret = ContactsSecret::generate(dice.entropy())
        .map_err(Fault::at("drawing the secret of the contacts"))?;
    let shares = split(&secret, 2, 3, dice.entropy()).map_err(Fault::at("splitting the secret"))?;
    let cards: Vec<Card> = shares
        .iter()
        .map(|share| Card {
            owner,
            text: share.to_card().to_string(),
        })
        .collect();
    let cards =
        <[Card; 3]>::try_from(cards).map_err(|_| Fault::new("three cards were asked for"))?;
    let way = of_contacts(&secret, &owner)?;
    Ok((cards, way))
}

fn of_contacts(secret: &ContactsSecret, owner: &WayOwner) -> Result<OpenWay, Fault> {
    let keys = OpenedWay::of_contacts(&Policy::strongest(), secret, owner, WayForm::ForTests)
        .map_err(Fault::at("the keys of the contacts"))?;
    Ok(OpenWay {
        member: owner.member,
        way: Way::Contacts,
        keys,
    })
}

/// Reads these cards into a computer.
///
/// # Errors
///
/// They are too few, or they do not belong together.
pub fn read_cards(cards: &[&Card]) -> Result<OpenWay, Fault> {
    let first = cards.first().ok_or_else(|| Fault::new("no card"))?;
    let shares = cards
        .iter()
        .map(|card| ContactShare::from_card(&card.text).map_err(Fault::at("reading a card")))
        .collect::<Result<Vec<ContactShare>, Fault>>()?;
    let secret = combine(&shares).map_err(Fault::at("putting the cards together"))?;
    of_contacts(&secret, &first.owner)
}

/// The domain and the program that our passkeys are made for.
#[must_use]
pub fn party() -> PasskeyParty {
    PasskeyParty {
        name: String::from("azlin.io"),
        origins: vec![String::from("https://app.azlin.io")],
    }
}

/// A passkey: the finger of a person.
pub struct Passkey {
    id: PasskeyId,
    key: Es256Key,
}

impl Passkey {
    /// Makes one.
    pub fn draw(dice: &mut Dice) -> Result<Passkey, Fault> {
        let mut id = [0; 16];
        dice.fill(&mut id)
            .map_err(Fault::at("the id of a passkey"))?;
        Ok(Passkey {
            id: PasskeyId::new(id.to_vec()).map_err(Fault::at("the id of a passkey"))?,
            key: Es256Key::generate(dice).map_err(Fault::at("the key of a passkey"))?,
        })
    }

    /// Its row in the signed list.
    pub fn listed(&self) -> Result<(PasskeyId, PasskeyKey), Fault> {
        // SubjectPublicKeyInfo of a P-256 key, up to the point.
        const HEAD: [u8; 26] = [
            0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06,
            0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
        ];
        let key = [HEAD.as_slice(), self.key.public_sec1()].concat();
        let key = PasskeyKey::new(&key).map_err(Fault::at("the key of a passkey"))?;
        Ok((self.id.clone(), key))
    }

    /// The person puts her finger on it and says yes to this entry.
    pub fn yes(&self, entry: &Hash48) -> Result<PasskeyProof, Fault> {
        const PRESENT_AND_VERIFIED: u8 = 0x05;
        let party = party();
        let origin = party
            .origins
            .first()
            .ok_or_else(|| Fault::new("our passkeys have no program"))?;
        let client = format!(
            r#"{{"type":"webauthn.get","challenge":"{}","origin":"{origin}","crossOrigin":false}}"#,
            URL_SAFE_NO_PAD.encode(entry.as_bytes())
        )
        .into_bytes();
        let mut chip = sha256(party.name.as_bytes()).to_vec();
        chip.push(PRESENT_AND_VERIFIED);
        chip.extend_from_slice(&0u32.to_be_bytes());
        let signed = [chip.as_slice(), &sha256(&client)].concat();
        let raw = self
            .key
            .sign(&signed)
            .map_err(Fault::at("the signature of a passkey"))?;
        let signature =
            es256_signature_to_der(&raw).ok_or_else(|| Fault::new("a signature of 64 bytes"))?;
        let document =
            |bytes: Vec<u8>| PasskeyDocument::new(bytes).map_err(Fault::at("a passkey's answer"));
        Ok(PasskeyProof {
            passkey: self.id.clone(),
            client_data: document(client)?,
            authenticator_data: document(chip)?,
            signature: PasskeySignature::new(signature)
                .map_err(Fault::at("the signature of a passkey"))?,
        })
    }
}
