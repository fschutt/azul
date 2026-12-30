//! What real envelopes say on their outside, and whether their signature holds.

use azlin_keys::seam::SeededEntropy;
use azlin_keys::strong::{wrap, Signer, StrongKeys, Target};
use azlin_keys::KeyBundle;
use azlin_regbase::StrongColumns;
use azlin_seams::SpaceId;
use azlin_spaces::HistoryMode;
use azlin_teamlog::Op;
use azlin_wire::values::Envelope;

use super::super::bed::*;
use super::*;

/// A laptop with real keys. Its number is `n`.
struct Laptop {
    n: u8,
    keys: StrongKeys,
}

impl Laptop {
    fn new(n: u8) -> Laptop {
        let bundle = KeyBundle::generate(&mut SeededEntropy::from_u64(u64::from(n)));
        let keys = StrongKeys::from_bundle(&bundle.expect("a bundle"));
        Laptop {
            n,
            keys: keys.expect("strong keys"),
        }
    }

    fn public(&self) -> PublicKeys {
        let public = self.keys.public().expect("public halves").to_bytes();
        let columns = StrongColumns::from_bytes(&public).expect("both keys");
        PublicKeys::from_columns(columns).expect("keys of a device")
    }

    /// Bob adds this laptop to his devices.
    fn is_bobs(&self, bed: &mut Bed) {
        let add = Op::DeviceAdd {
            member: member(BOB),
            device: device(self.n),
            keys: self.public(),
            note: None,
        };
        bed.team_adds(BOB, &[], add);
    }

    /// Seals key 1 of a space to somebody. `as_device` is the number that stands on the outside.
    fn seals(&self, about: &Ctx, to: &StrongKeys, as_device: u8) -> Vec<u8> {
        let public = to.public().expect("public halves");
        let target = Target {
            to: &public.kem,
            ctx: about,
        };
        let signer = Signer {
            device: &device(as_device),
            keys: &self.keys,
        };
        let draws = &mut SeededEntropy::from_u64(5);
        let sealed = wrap(&Policy::strongest(), &target, b"the key", &signer, draws);
        sealed.expect("sealed").to_bytes()
    }
}

/// Key 1 of this space, with the id that the first entry names.
fn first_key(space: SpaceId) -> NamedSpaceKey {
    NamedSpaceKey {
        space,
        epoch: epoch(1),
        id: id_of_key(1),
    }
}

/// Bob's laptop, which stands in the log of the team, a stranger's one, and the keys of Carol.
struct Three {
    bed: Bed,
    bobs: Laptop,
    stranger: Laptop,
    carol: Laptop,
}

impl Three {
    fn new() -> Three {
        let mut bed = Bed::new(HistoryMode::Full);
        let bobs = Laptop::new(0x41);
        bobs.is_bobs(&mut bed);
        Three {
            bed,
            bobs,
            stranger: Laptop::new(0x42),
            carol: Laptop::new(0x43),
        }
    }

    fn carols_key(&self) -> KeyId {
        KeyId::of_kem(&self.carol.keys.public().expect("public halves").kem)
    }

    /// A key for Carol with this envelope.
    fn key(&self, kind: WrapKind, sealed: Vec<u8>) -> WrappedKey {
        WrappedKey {
            envelope: Envelope::new(sealed).expect("a short envelope"),
            ..wrapped(kind, self.carols_key(), 1)
        }
    }

    fn text(&self) -> Ctx {
        let name = WrapName::Key {
            epoch: epoch(1),
            to: self.carols_key(),
        };
        first_key(SPACE).ctx(&name)
    }
}

/// Everything about the envelope is right but one thing.
#[test]
fn an_envelope_says_which_key_is_inside_for_whom_and_from_whom() {
    let all = Three::new();
    let Three {
        bed,
        bobs,
        stranger,
        carol,
    } = &all;
    let list = bed.list();
    let by_bob = |about: &Ctx| bobs.seals(about, &carol.keys, bobs.n);
    let (epoch, to) = (epoch(1), all.carols_key());
    let (key, older) = (Inside::Key(epoch), Inside::Older(epoch));
    let fits = |inside: Inside, kind, sealed| {
        let key = all.key(kind, sealed);
        inside.fits(&key, &list, &device(bobs.n))
    };

    let right = by_bob(&all.text());
    let link = by_bob(&first_key(SPACE).ctx(&WrapName::Older { epoch, to }));
    assert_eq!(fits(key, WrapKind::SpaceKey, right.clone()), Ok(()));
    assert_eq!(fits(older, WrapKind::Older, link.clone()), Ok(()));

    let name = WrapName::Key { epoch, to };
    let elsewhere = first_key(OTHER_SPACE).ctx(&name);
    let another = NamedSpaceKey {
        id: id_of_key(9),
        ..first_key(SPACE)
    };
    for (sealed, why, what) in [
        (
            by_bob(&elsewhere),
            WhyUnsound::Context,
            "it is of another space",
        ),
        (
            by_bob(&another.ctx(&name)),
            WhyUnsound::Context,
            "the list names another key 1",
        ),
        (
            link,
            WhyUnsound::Context,
            "it is the key for whoever has a later one",
        ),
        (
            bobs.seals(&all.text(), &stranger.keys, bobs.n),
            WhyUnsound::Recipient,
            "only the stranger can open it",
        ),
        (
            stranger.seals(&all.text(), &carol.keys, stranger.n),
            WhyUnsound::Signer,
            "another device made it",
        ),
        (vec![1, 2, 3], WhyUnsound::Suite, "it is no envelope"),
    ] {
        assert_eq!(fits(key, WrapKind::SpaceKey, sealed), Err(why), "{what}");
    }
    let no_such = Inside::Key(super::super::bed::epoch(2));
    let said = fits(no_such, WrapKind::SpaceKey, right);
    assert_eq!(said, Err(WhyUnsound::Context), "no entry names a key 2");
}

/// The server that the change comes to looks at the signatures. A laptop writes Bob's device on the outside, and Bob never sealed it.
#[test]
fn only_the_device_itself_signs_its_envelopes() {
    let all = Three::new();
    let Three {
        bed,
        bobs,
        stranger,
        carol,
    } = &all;
    let team = bed.team();
    let his = Sealer::of(&team, device(bobs.n));
    let right = bobs.seals(&all.text(), &carol.keys, bobs.n);
    let key = |sealed| all.key(WrapKind::SpaceKey, sealed);
    assert_eq!(his.signed(&key(right.clone())), Ok(()));

    let in_his_name = stranger.seals(&all.text(), &carol.keys, bobs.n);
    let said = his.signed(&key(in_his_name));
    assert_eq!(said, Err(WhyUnsound::Signature), "in his name");
    let theirs = stranger.seals(&all.text(), &carol.keys, stranger.n);
    let theirs = key(theirs);
    assert_eq!(his.signed(&theirs), Err(WhyUnsound::Signer), "their own");
    // The last bytes belong to the signature.
    let mut changed = right.clone();
    if let Some(last) = changed.last_mut() {
        *last ^= 1;
    }
    let said = his.signed(&key(changed));
    assert_eq!(said, Err(WhyUnsound::Signature), "one bit is another one");

    let both = [key(right), theirs.clone()];
    let wrong = Unsound {
        epoch: epoch(1),
        why: WhyUnsound::Signer,
    };
    assert_eq!(his.signed_all(&both), Err(wrong), "the second one");

    // The log of the team does not know the stranger's laptop. An account that it begins names it in the change itself.
    let unknown = Sealer::of(&team, device(stranger.n));
    assert_eq!(unknown.signed(&theirs), Err(WhyUnsound::Signer));
    let named = Sealer::with(device(stranger.n), &stranger.public());
    assert_eq!(named.signed(&theirs), Ok(()));
}
