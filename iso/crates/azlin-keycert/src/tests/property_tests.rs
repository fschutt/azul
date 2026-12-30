//! K16: 2,000 seeded random statements, certified, revoked, loaded in two different orders and checked at random
//! and edge times against a one-line reference model of the window and revocation rules.

use super::{at, cert, revocation, signer, MapDouble, Rng};
use crate::{
    Cert, Directory, Domain, KeyRefusal, KeySigner, MemorySigner, Role, SignerRevocation,
    Statement, Window,
};

const CASES: u64 = 2_000;
const SEED: u64 = 0x4B45_5943_4552_5431;
/// The keys the cases choose their four from: making a key costs more than a case.
const POOL: u8 = 16;
/// Every how many cases messages are signed too. The certificates and the revocations of every case carry real
/// signatures; what is left out in the other cases is the signature of a message under a certified key.
const SIGNED_EVERY: u64 = 8;
const DOMAIN: Domain = Domain::new("azlin-test-v1");
const MSG: &[u8] = b"the payload";

/// One certificate of a case, as the model sees it: the key is an index into the case's four keys.
struct Fact {
    role: Role,
    generation: u32,
    key: usize,
    from: i64,
    to: Option<i64>,
}

/// One revocation of a case, as the model sees it.
struct Rev {
    role: Role,
    key: usize,
    from: i64,
}

enum Item {
    Cert(Cert),
    Rev(SignerRevocation),
}

/// THE REFERENCE MODEL. A key is valid in a role at `t` iff some statement of it in that role has a window that
/// holds `t` and no revocation of it in that role has `from <= t`; otherwise it is revoked, expired, not yet valid
/// or unknown, in that order of precedence.
fn model(facts: &[Fact], revs: &[Rev], role: Role, key: usize, t: i64) -> Result<(), KeyRefusal> {
    let mine: Vec<&Fact> = facts
        .iter()
        .filter(|f| f.role == role && f.key == key)
        .collect();
    if mine.is_empty() {
        return Err(KeyRefusal::NoSuchKey);
    }
    if revs
        .iter()
        .any(|r| r.role == role && r.key == key && r.from <= t)
    {
        return Err(KeyRefusal::Revoked);
    }
    if mine
        .iter()
        .any(|f| f.from <= t && f.to.is_none_or(|end| t < end))
    {
        return Ok(());
    }
    if mine.iter().any(|f| f.from <= t) {
        Err(KeyRefusal::Expired)
    } else {
        Err(KeyRefusal::NotYetValid)
    }
}

/// The model of `windows(role)`: each statement's window, ended by the earliest revocation of its key, dropped
/// when that leaves no second, oldest first.
fn model_windows(facts: &[Fact], revs: &[Rev], keys: &[&MemorySigner], role: Role) -> Vec<Window> {
    let mut out: Vec<Window> = facts
        .iter()
        .filter(|f| f.role == role)
        .filter_map(|f| {
            let revoked = revs
                .iter()
                .filter(|r| r.role == role && r.key == f.key)
                .map(|r| r.from)
                .min();
            let end = [f.to, revoked].into_iter().flatten().min();
            if end.is_some_and(|end| end <= f.from) {
                return None;
            }
            Some(Window {
                key: keys[f.key].public_key().clone(),
                generation: f.generation,
                not_before: at(f.from),
                not_after: end.map(at),
            })
        })
        .collect();
    out.sort_by_key(|w| (w.not_before, w.generation));
    out
}

fn slot(role: Role) -> usize {
    match role {
        Role::Operator => 0,
        Role::Payments => 1,
        Role::Group => 2,
    }
}

fn random_role(rng: &mut Rng) -> Role {
    if rng.chance(50) {
        Role::Operator
    } else if rng.chance(80) {
        Role::Payments
    } else {
        Role::Group
    }
}

/// K16: for 2,000 seeded cases (the seed is in every failure message): random statements are encoded, parsed,
/// signed by a random map key generation, added in one order and in a random other order, and checked at random
/// and edge times: `Directory::check`, `Directory::verify` and `Directory::windows` equal the reference model,
/// whatever the order the rows were added in.
#[test]
fn k16_property_random_statements() {
    let (m1, m2) = (signer(0x6d), signer(0x6e));
    let double = MapDouble::new().with("g1", &m1).with("g2", &m2);
    let pool: Vec<MemorySigner> = (0..POOL).map(|n| signer(0x80 + n)).collect();
    for case in 0..CASES {
        let seed = SEED + case;
        let mut rng = Rng(seed);
        // four different keys of the pool
        let keys: Vec<&MemorySigner> = rng
            .shuffled(pool.len())
            .into_iter()
            .take(4)
            .map(|n| &pool[n])
            .collect();

        // the facts of the case: unique generations per role, any key, any window
        let mut generation = [0u32; 3];
        let mut facts = Vec::new();
        for _ in 0..(1 + rng.below(6)) {
            let role = random_role(&mut rng);
            generation[slot(role)] += 1 + u32::try_from(rng.below(3)).unwrap();
            let from = rng.range(0, 5_000);
            let to = if rng.chance(30) {
                None
            } else {
                Some(from + 1 + rng.range(0, 3_000))
            };
            facts.push(Fact {
                role,
                generation: generation[slot(role)],
                key: usize::try_from(rng.below(4)).unwrap(),
                from,
                to,
            });
        }
        let mut revs = Vec::new();
        for _ in 0..rng.below(4) {
            revs.push(Rev {
                role: random_role(&mut rng),
                key: usize::try_from(rng.below(4)).unwrap(),
                from: rng.range(0, 8_000),
            });
        }

        // the signed items: text round trip, one voucher or the other
        let mut items = Vec::new();
        for f in &facts {
            let st = Statement {
                role: f.role,
                generation: f.generation,
                key: keys[f.key].public_key().clone(),
                not_before: at(f.from),
                not_after: f.to.map(at),
                name: super::name(&rng.name()),
            };
            let (voucher, map) = if rng.chance(50) {
                ("g1", &m1)
            } else {
                ("g2", &m2)
            };
            let c = cert(st, voucher, map);
            let text = c.to_text().unwrap();
            let parsed = Cert::parse(&text).unwrap();
            assert_eq!(parsed, c, "seed {seed}");
            assert_eq!(parsed.to_text().unwrap(), text, "seed {seed}");
            items.push(Item::Cert(c));
        }
        for r in &revs {
            let (voucher, map) = if rng.chance(50) {
                ("g1", &m1)
            } else {
                ("g2", &m2)
            };
            let signed = revocation(r.role, &keys[r.key].key_id(), r.from, voucher, map);
            let text = signed.to_text().unwrap();
            let parsed = SignerRevocation::parse(&text).unwrap();
            assert_eq!(parsed, signed, "seed {seed}");
            assert_eq!(parsed.to_text().unwrap(), text, "seed {seed}");
            items.push(Item::Rev(signed));
        }

        // two directories: the order the facts were made in, and a random order
        let order = rng.shuffled(items.len());
        let mut in_order = Directory::new();
        let mut shuffled = Directory::new();
        for (dir, indexes) in [
            (&mut in_order, (0..items.len()).collect::<Vec<_>>()),
            (&mut shuffled, order),
        ] {
            for i in indexes {
                match &items[i] {
                    Item::Cert(c) => dir.add_cert(&double, at(100), c.clone()).unwrap(),
                    Item::Rev(r) => dir.add_revocation(&double, at(100), r.clone()).unwrap(),
                }
            }
        }

        // the times: random ones, and the edge of every window and revocation
        let mut times: Vec<i64> = (0..6).map(|_| rng.range(-5, 9_000)).collect();
        for f in &facts {
            times.extend([
                f.from - 1,
                f.from,
                f.to.unwrap_or(f.from) - 1,
                f.to.unwrap_or(f.from),
            ]);
        }
        for r in &revs {
            times.extend([r.from - 1, r.from]);
        }

        for dir in [&in_order, &shuffled] {
            for role in Role::ALL {
                for (k, key) in keys.iter().enumerate() {
                    for &t in &times {
                        assert_eq!(
                            dir.check(role, &key.key_id(), at(t)).map(|_| ()),
                            model(&facts, &revs, role, k, t),
                            "seed {seed}: {role} key {k} at {t}"
                        );
                    }
                }
                assert_eq!(
                    dir.windows(role),
                    model_windows(&facts, &revs, &keys, role),
                    "seed {seed}: windows of {role}"
                );
            }
        }

        // real signatures at a few times: `verify` is the model's verdict, and a vouched key is the one asked for
        if case % SIGNED_EVERY != 0 {
            continue;
        }
        for _ in 0..3 {
            let role = random_role(&mut rng);
            let k = usize::try_from(rng.below(4)).unwrap();
            let t = times[usize::try_from(rng.below(times.len() as u64)).unwrap()];
            let sig = keys[k].sign(&DOMAIN, MSG).unwrap();
            let got = in_order
                .verify(role, &keys[k].key_id(), at(t), &DOMAIN, MSG, &sig)
                .map(|v| (v.role(), *v.key_id()));
            let want = model(&facts, &revs, role, k, t).map(|()| (role, keys[k].key_id()));
            assert_eq!(got, want, "seed {seed}: verify {role} key {k} at {t}");
            // another key's signature never verifies under this key's id
            let other = (k + 1) % 4;
            let theirs = keys[other].sign(&DOMAIN, MSG).unwrap();
            let forged = in_order.verify(role, &keys[k].key_id(), at(t), &DOMAIN, MSG, &theirs);
            assert!(
                forged.is_err(),
                "seed {seed}: a signature of key {other} verified as key {k}"
            );
        }
    }
}
