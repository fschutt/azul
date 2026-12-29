//! K2 to K10 and K17: the rules of the directory, through `Cert`, `SignerRevocation` and `Directory` only.

use super::{at, cert, half_of, map_id, revocation, signer, statement, with_flipped, MapDouble};
use crate::{
    key_id_text, Cert, CertRefusal, Directory, Domain, KeyRefusal, KeySigner, MapKeyId,
    MemorySigner, Role, SignatureSet, SignerId, SignerPublic, SignerRevocation, Statement, Window,
    MAX_CERTS_PER_ROLE, MAX_MAP_KEY_ID, MAX_REVOCATIONS,
};

/// The time the directory is filled at (the verifier's clock when it loads the rows).
const NOW: i64 = 100;
/// A signature domain such as a service would use (the real ones are registered by S5).
const DOMAIN: Domain = Domain::new("azlin-test-v1");
const MSG: &[u8] = b"the payload";

/// Two map key generations, `g1` and `g2`, and a `MapKeys` that knows both.
fn maps() -> (MemorySigner, MemorySigner, MapDouble) {
    let (g1, g2) = (signer(0x6d), signer(0x6e));
    let double = MapDouble::new().with("g1", &g1).with("g2", &g2);
    (g1, g2, double)
}

fn verdict(d: &Directory, role: Role, key: &MemorySigner, time: i64) -> Result<u32, KeyRefusal> {
    let sig = key.sign(&DOMAIN, MSG).unwrap();
    d.verify(role, &key.key_id(), at(time), &DOMAIN, MSG, &sig)
        .map(|v| v.generation())
}

/// The voucher a role key would name to vouch for itself: as much of its id as a [`MapKeyId`] holds. The whole
/// id does not fit in one.
fn own_name_of(key: &MemorySigner) -> MapKeyId {
    let id = key_id_text(&key.key_id());
    assert!(MapKeyId::new(&id).is_err(), "a key id is no map key id");
    MapKeyId::new(&id[..MAX_MAP_KEY_ID]).unwrap()
}

/// K2: every field of a statement is signed. Each of role, generation, key, not_before, not_after (to a later
/// end, to none, from none), name and voucher is changed by one step with the signature kept: the directory
/// refuses it with `BadVoucherSignature`, and nothing comes in.
#[test]
fn k2_every_field_of_a_statement_is_signed() {
    let (g1, _g2, double) = maps();
    let (key, other) = (signer(0x70), signer(0x71));
    for not_after in [Some(2_000_000), None] {
        let base = cert(
            statement(Role::Payments, 3, &key, 1_000, not_after, "payments-1"),
            "g1",
            &g1,
        );
        // the control: the untouched certificate is taken
        Directory::new()
            .add_cert(&double, at(NOW), base.clone())
            .unwrap();

        // one bit of the post-quantum half: the classical half of the key stays as it is
        let mut flipped_bit = key.public_key().to_bytes();
        *flipped_bit.last_mut().unwrap() ^= 1;
        let flipped_bit = SignerPublic::from_bytes(&flipped_bit).unwrap();
        let mut steps: Vec<(&str, Cert)> = Vec::new();
        let mut step = |field: &'static str, change: &dyn Fn(&mut Cert)| {
            let mut tampered = base.clone();
            change(&mut tampered);
            steps.push((field, tampered));
        };
        step("role", &|c| c.statement.role = Role::Operator);
        step("generation", &|c| c.statement.generation += 1);
        step("key (another key)", &|c| {
            c.statement.key = other.public_key().clone()
        });
        step("key (one bit)", &|c| {
            c.statement.key = flipped_bit.clone();
        });
        step("not_before", &|c| c.statement.not_before = at(1_001));
        step("not_after", &|c| {
            c.statement.not_after = Some(at(not_after.map_or(5_000_000, |n| n + 1)));
        });
        if not_after.is_some() {
            step("not_after (to none)", &|c| c.statement.not_after = None);
        }
        step("name", &|c| c.statement.name = super::name("payments-2"));
        step("voucher", &|c| c.voucher = map_id("g2"));
        step("sig (one bit of the classical one)", &|c| {
            c.sig = with_flipped(&c.sig, 55)
        });
        step("sig (one bit of the post-quantum one)", &|c| {
            c.sig = with_flipped(&c.sig, 143)
        });
        assert!(steps.len() >= 10);
        for (field, tampered) in steps {
            let mut d = Directory::new();
            assert_eq!(
                d.add_cert(&double, at(NOW), tampered),
                Err(CertRefusal::BadVoucherSignature),
                "{field} (not_after {not_after:?})"
            );
            for role in Role::ALL {
                assert_eq!(d.cert_count(role), 0, "{field}: nothing came in");
            }
        }
    }
}

/// K3: a certificate of one role never verifies another role, and the role is inside the signed bytes.
#[test]
fn k3_a_cert_of_one_role_never_verifies_another_role() {
    let (g1, _g2, double) = maps();
    let operator = signer(0x6f);
    let issued = cert(
        statement(Role::Operator, 1, &operator, 0, None, "operator-1"),
        "g1",
        &g1,
    );
    let mut d = Directory::new();
    d.add_cert(&double, at(NOW), issued.clone()).unwrap();
    let sig = operator.sign(&DOMAIN, MSG).unwrap();
    let id = operator.key_id();

    // in its own role it verifies
    let ok = d
        .verify(Role::Operator, &id, at(NOW), &DOMAIN, MSG, &sig)
        .unwrap();
    assert_eq!(
        (ok.role(), *ok.key_id(), ok.generation()),
        (Role::Operator, id, 1)
    );
    // in the other role: the same key, the same signature, the same time, no such key
    assert_eq!(
        d.verify(Role::Payments, &id, at(NOW), &DOMAIN, MSG, &sig)
            .unwrap_err(),
        KeyRefusal::NoSuchKey
    );
    assert_eq!(
        d.check(Role::Payments, &id, at(NOW)).unwrap_err(),
        KeyRefusal::NoSuchKey
    );
    assert!(d.windows(Role::Payments).is_empty());

    // the role is inside the signed bytes: flip it in the text and the signature fails
    let text = issued.to_text().unwrap();
    assert!(text.contains("role=operator"));
    let flipped = Cert::parse(&text.replace("role=operator", "role=payments")).unwrap();
    assert_eq!(flipped.statement.role, Role::Payments);
    let mut other = Directory::new();
    assert_eq!(
        other.add_cert(&double, at(NOW), flipped),
        Err(CertRefusal::BadVoucherSignature)
    );
    assert_eq!(other.cert_count(Role::Payments), 0);

    // the key may be certified for both roles, if the map key says so twice: two statements, two lookups
    let both = cert(
        statement(
            Role::Payments,
            1,
            &operator,
            0,
            None,
            "operator-as-payments",
        ),
        "g1",
        &g1,
    );
    d.add_cert(&double, at(NOW), both).unwrap();
    assert!(d.check(Role::Payments, &id, at(NOW)).is_ok());
    assert!(d.check(Role::Operator, &id, at(NOW)).is_ok());
}

/// K4: the window is `not_before <= at < not_after`; `None` never ends.
#[test]
fn k4_window_edges() {
    let (g1, _g2, double) = maps();
    let key = signer(0x70);
    let mut d = Directory::new();
    d.add_cert(
        &double,
        at(NOW),
        cert(
            statement(Role::Payments, 1, &key, 1_000, Some(2_000), "closed"),
            "g1",
            &g1,
        ),
    )
    .unwrap();
    let id = key.key_id();
    let sig = key.sign(&DOMAIN, MSG).unwrap();
    for (time, want) in [
        (i64::MIN, Err(KeyRefusal::NotYetValid)),
        (999, Err(KeyRefusal::NotYetValid)),
        (1_000, Ok(())),
        (1_001, Ok(())),
        (1_999, Ok(())),
        (2_000, Err(KeyRefusal::Expired)),
        (2_001, Err(KeyRefusal::Expired)),
        (i64::MAX, Err(KeyRefusal::Expired)),
    ] {
        assert_eq!(
            d.check(Role::Payments, &id, at(time)).map(|_| ()),
            want,
            "check at {time}"
        );
        assert_eq!(
            d.verify(Role::Payments, &id, at(time), &DOMAIN, MSG, &sig)
                .map(|_| ()),
            want,
            "verify at {time}"
        );
    }
    // the statement `check` returns is the one that holds the time
    assert_eq!(
        d.check(Role::Payments, &id, at(1_500)).unwrap().generation,
        1
    );

    // None never ends
    let open = signer(0x71);
    d.add_cert(
        &double,
        at(NOW),
        cert(
            statement(Role::Payments, 2, &open, 1_000, None, "open"),
            "g1",
            &g1,
        ),
    )
    .unwrap();
    let open_id = open.key_id();
    assert_eq!(
        d.check(Role::Payments, &open_id, at(999)).unwrap_err(),
        KeyRefusal::NotYetValid
    );
    for time in [1_000, 2_000, 1_000_000_000_000, i64::MAX] {
        assert!(
            d.check(Role::Payments, &open_id, at(time)).is_ok(),
            "an open window holds {time}"
        );
    }
}

/// K5: a revocation at T: verify at T-1 passes, at T fails, and it is retroactive by design (a revocation the
/// verifier learns at `now` can name an earlier `from`). A revocation signed by an unknown voucher, or by a role
/// key that claims a map key's name, is refused and changes nothing. The verdict does not depend on whether the
/// revocation or the certificate arrives first.
#[test]
fn k5_a_revoked_key_fails_from_its_time_and_not_before() {
    let (g1, g2, double) = maps();
    let key = signer(0x70);
    let id = key.key_id();
    let t = 5_000;
    let certificate = cert(
        statement(Role::Payments, 1, &key, 0, None, "payments"),
        "g1",
        &g1,
    );
    let revoke = revocation(Role::Payments, &id, t, "g2", &g2);

    for revocation_first in [false, true] {
        let mut d = Directory::new();
        if revocation_first {
            d.add_revocation(&double, at(NOW), revoke.clone()).unwrap();
            // a revoked key that is not certified yet is still no key
            assert_eq!(
                d.check(Role::Payments, &id, at(0)).unwrap_err(),
                KeyRefusal::NoSuchKey
            );
            d.add_cert(&double, at(NOW), certificate.clone()).unwrap();
        } else {
            d.add_cert(&double, at(NOW), certificate.clone()).unwrap();
            assert_eq!(verdict(&d, Role::Payments, &key, t), Ok(1));
            d.add_revocation(&double, at(NOW), revoke.clone()).unwrap();
        }
        for (time, want) in [
            (0, Ok(1)),
            (t - 1, Ok(1)),
            (t, Err(KeyRefusal::Revoked)),
            (t + 1, Err(KeyRefusal::Revoked)),
            (i64::MAX, Err(KeyRefusal::Revoked)),
        ] {
            assert_eq!(
                verdict(&d, Role::Payments, &key, time),
                want,
                "at {time} (revocation first: {revocation_first})"
            );
        }
        assert_eq!(
            d.check(Role::Payments, &id, at(t)).unwrap_err(),
            KeyRefusal::Revoked
        );
        // the same revocation again is a no-op
        d.add_revocation(&double, at(NOW), revoke.clone()).unwrap();
        assert_eq!(d.revocation_count(), 1);
    }

    // refusals: they change nothing
    let mut d = Directory::new();
    d.add_cert(&double, at(NOW), certificate).unwrap();
    d.add_revocation(&double, at(NOW), revoke).unwrap();
    let rogue = signer(0x99);
    let unknown_voucher =
        SignerRevocation::issue(Role::Payments, id, at(1), map_id("g9"), &rogue).unwrap();
    assert_eq!(
        d.add_revocation(&double, at(NOW), unknown_voucher),
        Err(CertRefusal::UnknownMapKey)
    );
    // the payments key itself signs a revocation of itself and says "g1": a role key is no map key
    let by_the_key =
        SignerRevocation::issue(Role::Payments, id, at(1), map_id("g1"), &key).unwrap();
    assert_eq!(
        d.add_revocation(&double, at(NOW), by_the_key),
        Err(CertRefusal::BadVoucherSignature)
    );
    // the operator key names itself as the voucher
    let operator = signer(0x6f);
    let own_name = own_name_of(&operator);
    let by_operator =
        SignerRevocation::issue(Role::Payments, id, at(1), own_name, &operator).unwrap();
    assert_eq!(
        d.add_revocation(&double, at(NOW), by_operator),
        Err(CertRefusal::UnknownMapKey)
    );
    // a revocation signed under the certificate's domain is not one
    let wrong_domain = {
        let mut r = revocation(Role::Payments, &id, 1, "g1", &g1);
        let text = r.signed_text().unwrap();
        r.sig = g1.sign(&crate::CERT_DOMAIN, text.as_bytes()).unwrap();
        r
    };
    assert_eq!(
        d.add_revocation(&double, at(NOW), wrong_domain),
        Err(CertRefusal::BadVoucherSignature)
    );
    assert_eq!(d.revocation_count(), 1);
    assert_eq!(verdict(&d, Role::Payments, &key, t - 1), Ok(1));

    // retroactive by design: learned at 100, effective from 50
    let mut d = Directory::new();
    d.add_cert(
        &double,
        at(NOW),
        cert(statement(Role::Payments, 1, &key, 0, None, "p"), "g1", &g1),
    )
    .unwrap();
    d.add_revocation(
        &double,
        at(NOW),
        revocation(Role::Payments, &id, 50, "g1", &g1),
    )
    .unwrap();
    assert_eq!(verdict(&d, Role::Payments, &key, 49), Ok(1));
    assert_eq!(
        verdict(&d, Role::Payments, &key, 50),
        Err(KeyRefusal::Revoked)
    );
    assert_eq!(
        verdict(&d, Role::Payments, &key, NOW - 1),
        Err(KeyRefusal::Revoked)
    );
    // two revocations of one key: the earlier `from` rules, and a later one cannot undo it
    d.add_revocation(
        &double,
        at(NOW),
        revocation(Role::Payments, &id, 70, "g1", &g1),
    )
    .unwrap();
    d.add_revocation(
        &double,
        at(NOW),
        revocation(Role::Payments, &id, 20, "g1", &g1),
    )
    .unwrap();
    assert_eq!(verdict(&d, Role::Payments, &key, 19), Ok(1));
    assert_eq!(
        verdict(&d, Role::Payments, &key, 20),
        Err(KeyRefusal::Revoked)
    );
    assert_eq!(d.revocation_count(), 3);
    // a revocation names a role: the operator key of the same id is not touched
    let operator_cert = cert(
        statement(Role::Operator, 1, &key, 0, None, "same key as operator"),
        "g1",
        &g1,
    );
    d.add_cert(&double, at(NOW), operator_cert).unwrap();
    assert_eq!(verdict(&d, Role::Operator, &key, 1_000), Ok(1));
}

/// K6: an unknown map key, a bad voucher signature and a map key that is not valid at `now` each refuse the
/// certificate, with their own error, and nothing comes in.
#[test]
fn k6_unknown_map_key_or_bad_voucher_signature_refuses_the_cert() {
    let g1 = signer(0x6d);
    let g3 = signer(0x6c);
    let double = MapDouble::new()
        .with("g1", &g1)
        .with_window("g3", &g3, 1_000, Some(2_000));
    let key = signer(0x70);
    let st = statement(Role::Payments, 1, &key, 0, None, "payments");
    let mut d = Directory::new();

    assert_eq!(
        d.add_cert(&double, at(NOW), cert(st.clone(), "g9", &g1)),
        Err(CertRefusal::UnknownMapKey),
        "a generation the verifier does not know"
    );
    let rogue = signer(0x99);
    assert_eq!(
        d.add_cert(&double, at(NOW), cert(st.clone(), "g1", &rogue)),
        Err(CertRefusal::BadVoucherSignature),
        "the right name, someone else's signature"
    );
    let by_g3 = cert(st.clone(), "g3", &g3);
    for (now, label) in [(999, "not yet active"), (2_000, "retired")] {
        assert_eq!(
            d.add_cert(&double, at(now), by_g3.clone()),
            Err(CertRefusal::MapKeyNotValid),
            "{label}"
        );
    }
    assert_eq!(d.cert_count(Role::Payments), 0, "nothing came in");
    assert_eq!(
        d.check(Role::Payments, &key.key_id(), at(NOW)).unwrap_err(),
        KeyRefusal::NoSuchKey
    );
    // the control: the same certificate while its map key is valid
    d.add_cert(&double, at(1_500), by_g3).unwrap();
    assert_eq!(d.cert_count(Role::Payments), 1);
}

/// K7: a rotation. Generation 1 ends at T, generation 2 starts at T-3600: both verify in the overlap and only 2
/// after T.
#[test]
fn k7_rotation_overlap() {
    let (g1, _g2, double) = maps();
    let (old, new) = (signer(0x70), signer(0x71));
    let t = 1_000_000;
    let mut d = Directory::new();
    d.add_cert(
        &double,
        at(NOW),
        cert(
            statement(Role::Payments, 1, &old, 0, Some(t), "old"),
            "g1",
            &g1,
        ),
    )
    .unwrap();
    d.add_cert(
        &double,
        at(NOW),
        cert(
            statement(Role::Payments, 2, &new, t - 3_600, None, "new"),
            "g1",
            &g1,
        ),
    )
    .unwrap();
    for (time, old_says, new_says) in [
        (t - 3_601, Ok(1), Err(KeyRefusal::NotYetValid)),
        (t - 3_600, Ok(1), Ok(2)),
        (t - 1, Ok(1), Ok(2)),
        (t, Err(KeyRefusal::Expired), Ok(2)),
        (t + 1, Err(KeyRefusal::Expired), Ok(2)),
    ] {
        assert_eq!(
            verdict(&d, Role::Payments, &old, time),
            old_says,
            "old at {time}"
        );
        assert_eq!(
            verdict(&d, Role::Payments, &new, time),
            new_says,
            "new at {time}"
        );
    }
    // the directory lists both, oldest first
    let windows = d.windows(Role::Payments);
    assert_eq!(
        windows.iter().map(|w| w.generation).collect::<Vec<_>>(),
        vec![1, 2]
    );
}

/// K8: a role key cannot vouch for itself. The type forbids it (the voucher is a `MapKeyId`, see the doctest of
/// `Cert`); a certificate that names a role key's id, or claims a map key's name with a role key's signature,
/// is refused by the `MapKeys` double.
#[test]
fn k8_a_role_key_cannot_vouch_for_itself() {
    let (g1, _g2, double) = maps();
    let operator = signer(0x6f);
    let st = statement(Role::Operator, 1, &operator, 0, None, "operator");
    let own_name = || own_name_of(&operator);
    let mut d = Directory::new();

    let selfie = Cert::issue(st.clone(), own_name(), &operator).unwrap();
    assert_eq!(
        d.add_cert(&double, at(NOW), selfie),
        Err(CertRefusal::UnknownMapKey)
    );
    let claims_g1 = Cert::issue(st.clone(), map_id("g1"), &operator).unwrap();
    assert_eq!(
        d.add_cert(&double, at(NOW), claims_g1),
        Err(CertRefusal::BadVoucherSignature)
    );

    // a role key that IS in the directory cannot vouch for a second one either
    d.add_cert(&double, at(NOW), cert(st, "g1", &g1)).unwrap();
    let second = signer(0x71);
    let by_the_first = Cert::issue(
        statement(Role::Operator, 2, &second, 0, None, "second"),
        own_name(),
        &operator,
    )
    .unwrap();
    assert_eq!(
        d.add_cert(&double, at(NOW), by_the_first),
        Err(CertRefusal::UnknownMapKey)
    );
    assert_eq!(d.cert_count(Role::Operator), 1);
}

/// K9: the directory is bounded: the 65th certificate of a role and the 257th revocation are refused with `Full`,
/// nothing is evicted, and an identical repeat at the limit is a no-op.
#[test]
fn k9_the_directory_is_bounded() {
    let (g1, _g2, double) = maps();
    let keys: Vec<MemorySigner> = (0..=u8::try_from(MAX_CERTS_PER_ROLE).unwrap())
        .map(|i| signer(0x80 + i))
        .collect();
    let mut d = Directory::new();
    let mut first = None;
    for (i, key) in keys.iter().take(MAX_CERTS_PER_ROLE).enumerate() {
        let c = cert(
            statement(
                Role::Payments,
                u32::try_from(i).unwrap(),
                key,
                0,
                None,
                "key",
            ),
            "g1",
            &g1,
        );
        first.get_or_insert_with(|| c.clone());
        d.add_cert(&double, at(NOW), c).unwrap();
    }
    assert_eq!(d.cert_count(Role::Payments), MAX_CERTS_PER_ROLE);
    let over = cert(
        statement(
            Role::Payments,
            u32::try_from(MAX_CERTS_PER_ROLE).unwrap(),
            &keys[MAX_CERTS_PER_ROLE],
            0,
            None,
            "one too many",
        ),
        "g1",
        &g1,
    );
    assert_eq!(
        d.add_cert(&double, at(NOW), over.clone()),
        Err(CertRefusal::Full {
            limit: MAX_CERTS_PER_ROLE
        })
    );
    assert_eq!(d.cert_count(Role::Payments), MAX_CERTS_PER_ROLE);
    // nothing evicted: the first and the last still verify, the refused one is unknown
    assert_eq!(verdict(&d, Role::Payments, &keys[0], 1_000), Ok(0));
    assert_eq!(
        verdict(&d, Role::Payments, &keys[MAX_CERTS_PER_ROLE - 1], 1_000),
        Ok(u32::try_from(MAX_CERTS_PER_ROLE - 1).unwrap())
    );
    assert_eq!(
        verdict(&d, Role::Payments, &keys[MAX_CERTS_PER_ROLE], 1_000),
        Err(KeyRefusal::NoSuchKey)
    );
    // an identical repeat of a held certificate costs no slot and is not refused
    d.add_cert(&double, at(NOW), first.unwrap()).unwrap();
    // the other role has its own 64
    d.add_cert(
        &double,
        at(NOW),
        cert(
            statement(
                Role::Operator,
                0,
                &keys[MAX_CERTS_PER_ROLE],
                0,
                None,
                "operator",
            ),
            "g1",
            &g1,
        ),
    )
    .unwrap();
    assert_eq!(d.cert_count(Role::Operator), 1);

    // revocations
    let id_of = |n: usize| {
        let mut id = [0; SignerId::LEN];
        id[..8].copy_from_slice(&u64::try_from(n).unwrap().to_le_bytes());
        SignerId::from_bytes(id)
    };
    let mut kept_first = None;
    for n in 0..MAX_REVOCATIONS {
        let r = revocation(
            Role::Payments,
            &id_of(n),
            1_000 + i64::try_from(n).unwrap(),
            "g1",
            &g1,
        );
        kept_first.get_or_insert_with(|| r.clone());
        d.add_revocation(&double, at(NOW), r).unwrap();
    }
    assert_eq!(d.revocation_count(), MAX_REVOCATIONS);
    let over = revocation(Role::Payments, &id_of(MAX_REVOCATIONS), 1, "g1", &g1);
    assert_eq!(
        d.add_revocation(&double, at(NOW), over),
        Err(CertRefusal::Full {
            limit: MAX_REVOCATIONS
        })
    );
    assert_eq!(d.revocation_count(), MAX_REVOCATIONS);
    // nothing evicted: the first revocation still works (its key is not certified, but it is held and
    // a repeat is a no-op, not a new slot)
    d.add_revocation(&double, at(NOW), kept_first.unwrap())
        .unwrap();
    assert_eq!(d.revocation_count(), MAX_REVOCATIONS);
}

/// K10: two keys for one generation are a conflict. Whichever arrives second is refused with `Conflict` naming
/// the role and the generation, and neither is trusted (architecture E9: "neither wins"); nothing else changes,
/// and the verdict does not depend on the order.
#[test]
fn k10_two_keys_for_one_generation_are_a_conflict() {
    let (g1, g2, double) = maps();
    let (k1, k2) = (signer(0x70), signer(0x71));
    let a = cert(
        statement(Role::Payments, 3, &k1, 0, None, "first"),
        "g1",
        &g1,
    );
    let b = cert(
        statement(Role::Payments, 3, &k2, 0, None, "second"),
        "g1",
        &g1,
    );
    let next_key = signer(0x72);
    let next = cert(
        statement(Role::Payments, 4, &next_key, 0, None, "next"),
        "g1",
        &g1,
    );
    let operator_key = signer(0x73);
    let operator = cert(
        statement(Role::Operator, 3, &operator_key, 0, None, "operator"),
        "g1",
        &g1,
    );
    let fork = CertRefusal::Conflict {
        role: Role::Payments,
        generation: 3,
    };

    for (first, second, first_key, second_key) in [(&a, &b, &k1, &k2), (&b, &a, &k2, &k1)] {
        let mut d = Directory::new();
        d.add_cert(&double, at(NOW), first.clone()).unwrap();
        assert!(verdict(&d, Role::Payments, first_key, 1_000).is_ok());
        assert_eq!(
            d.add_cert(&double, at(NOW), second.clone()),
            Err(fork.clone())
        );
        // neither wins
        assert_eq!(
            verdict(&d, Role::Payments, first_key, 1_000),
            Err(KeyRefusal::Forked { generation: 3 })
        );
        assert_eq!(
            verdict(&d, Role::Payments, second_key, 1_000),
            Err(KeyRefusal::NoSuchKey)
        );
        assert!(d.windows(Role::Payments).is_empty());
        // nothing evicted, nothing added
        assert_eq!(d.cert_count(Role::Payments), 1);
        // it stays so: the same certificates offered again are conflicts, not resurrections
        for again in [&a, &b] {
            assert_eq!(
                d.add_cert(&double, at(NOW), again.clone()),
                Err(fork.clone())
            );
        }
        assert_eq!(d.cert_count(Role::Payments), 1);
        // other generations and the other role are untouched
        d.add_cert(&double, at(NOW), next.clone()).unwrap();
        d.add_cert(&double, at(NOW), operator.clone()).unwrap();
        assert_eq!(verdict(&d, Role::Payments, &next_key, 1_000), Ok(4));
        assert_eq!(verdict(&d, Role::Operator, &operator_key, 1_000), Ok(3));
    }

    // a conflicting certificate that the map key did not sign forks nothing: here the second key signs its own
    let mut d = Directory::new();
    d.add_cert(&double, at(NOW), a.clone()).unwrap();
    let forged = Cert::issue(b.statement.clone(), map_id("g1"), &k2).unwrap();
    assert_eq!(
        d.add_cert(&double, at(NOW), forged),
        Err(CertRefusal::BadVoucherSignature)
    );
    assert_eq!(verdict(&d, Role::Payments, &k1, 1_000), Ok(3));

    // the same key with another window for the same generation is a fork too: one number, different content
    let longer = cert(
        statement(Role::Payments, 3, &k1, 0, Some(9_999), "first"),
        "g1",
        &g1,
    );
    assert_eq!(d.add_cert(&double, at(NOW), longer), Err(fork.clone()));
    assert_eq!(
        verdict(&d, Role::Payments, &k1, 1_000),
        Err(KeyRefusal::Forked { generation: 3 })
    );

    // the same statement vouched for by another map key generation is no fork (a re-vouch after a map key
    // rotation): a no-op
    let mut d = Directory::new();
    d.add_cert(&double, at(NOW), a.clone()).unwrap();
    let revouched = cert(
        statement(Role::Payments, 3, &k1, 0, None, "first"),
        "g2",
        &g2,
    );
    d.add_cert(&double, at(NOW), revouched).unwrap();
    assert_eq!(verdict(&d, Role::Payments, &k1, 1_000), Ok(3));
    assert_eq!(d.cert_count(Role::Payments), 1);
}

/// K17: `windows(role)` lists the verified certificates of the role sorted by `not_before`; a revoked key's window
/// ends at the revocation's `from` (and is gone when that is not after its start); a forked generation has none;
/// a key never appears under another role.
#[test]
fn k17_windows_are_the_certs_minus_what_a_revocation_ended() {
    let (g1, _g2, double) = maps();
    let (a, b, c, d_key, e, f) = (
        signer(0x70),
        signer(0x71),
        signer(0x72),
        signer(0x73),
        signer(0x74),
        signer(0x75),
    );
    let operator = signer(0x6f);
    let mut dir = Directory::new();
    let mut add = |st: Statement| dir.add_cert(&double, at(NOW), cert(st, "g1", &g1)).unwrap();
    add(statement(Role::Payments, 1, &a, 500, Some(2_000), "a"));
    add(statement(Role::Payments, 2, &b, 100, None, "b"));
    add(statement(Role::Payments, 3, &c, 1_500, Some(3_000), "c"));
    add(statement(Role::Payments, 4, &d_key, 2_500, None, "d"));
    add(statement(Role::Operator, 1, &operator, 0, None, "operator"));
    // generation 5 is forked: two keys
    add(statement(Role::Payments, 5, &e, 0, None, "e"));
    assert!(dir
        .add_cert(
            &double,
            at(NOW),
            cert(statement(Role::Payments, 5, &f, 0, None, "f"), "g1", &g1)
        )
        .is_err());
    // c is revoked from 1800 (its window ends there); d from 2400, before its start (no window left); a from
    // 5000, after its own end (the statement's end stays)
    for (key, from) in [(&c, 1_800), (&d_key, 2_400), (&a, 5_000)] {
        dir.add_revocation(
            &double,
            at(NOW),
            revocation(Role::Payments, &key.key_id(), from, "g1", &g1),
        )
        .unwrap();
    }
    let window = |key: &MemorySigner, generation: u32, from: i64, to: Option<i64>| Window {
        key: key.public_key().clone(),
        generation,
        not_before: at(from),
        not_after: to.map(at),
    };
    assert_eq!(
        dir.windows(Role::Payments),
        vec![
            window(&b, 2, 100, None),
            window(&a, 1, 500, Some(2_000)),
            window(&c, 3, 1_500, Some(1_800)),
        ]
    );
    assert_eq!(
        dir.windows(Role::Operator),
        vec![window(&operator, 1, 0, None)]
    );
    // a key never appears under another role
    let operator_key = operator.public_key().clone();
    assert!(dir
        .windows(Role::Payments)
        .iter()
        .all(|w| w.key != operator_key));
    assert!(Directory::new().windows(Role::Payments).is_empty());
    // the windows agree with `check` at their edges
    for w in dir.windows(Role::Payments) {
        assert!(dir.check(Role::Payments, &w.key.id(), w.not_before).is_ok());
        if let Some(end) = w.not_after {
            assert!(dir.check(Role::Payments, &w.key.id(), end).is_err());
            assert!(dir
                .check(
                    Role::Payments,
                    &w.key.id(),
                    end.minus(azlin_proto::units::Secs::new(1))
                )
                .is_ok());
        }
    }
}

/// A rotation that keeps the key and extends the window: two generations of one key; the window of either
/// holds the time, and a revocation of the key (by id) ends both.
#[test]
fn x1_a_key_renewed_under_a_later_generation_keeps_one_id() {
    let (g1, g2, double) = maps();
    let key = signer(0x70);
    let mut d = Directory::new();
    for (generation, from, to) in [(1, 0, Some(1_000)), (2, 900, None)] {
        d.add_cert(
            &double,
            at(NOW),
            cert(
                statement(Role::Payments, generation, &key, from, to, "renewed"),
                "g1",
                &g1,
            ),
        )
        .unwrap();
    }
    assert_eq!(verdict(&d, Role::Payments, &key, 500), Ok(1));
    assert_eq!(
        verdict(&d, Role::Payments, &key, 950),
        Ok(2),
        "the later generation answers in the overlap"
    );
    assert_eq!(verdict(&d, Role::Payments, &key, 5_000), Ok(2));
    d.add_revocation(
        &double,
        at(NOW),
        revocation(Role::Payments, &key.key_id(), 2_000, "g2", &g2),
    )
    .unwrap();
    assert_eq!(verdict(&d, Role::Payments, &key, 1_999), Ok(2));
    assert_eq!(
        verdict(&d, Role::Payments, &key, 2_000),
        Err(KeyRefusal::Revoked)
    );
    // windows: both, the second one cut at the revocation
    let w = d.windows(Role::Payments);
    assert_eq!(w.len(), 2);
    assert_eq!(w[1].not_after, Some(at(2_000)));
}

/// A key put together from the classical half of one key and the post-quantum half of another belongs to
/// nobody: even when the map key vouches for it, neither of the two signs for it, because a set counts only when
/// BOTH its signatures are of the certified key.
#[test]
fn x2_a_key_put_together_from_two_keys_is_signed_for_by_neither() {
    let (g1, _g2, double) = maps();
    let (a, b) = (signer(0x70), signer(0x71));
    let (of_a, of_b) = (a.public_key().to_bytes(), b.public_key().to_bytes());
    // the suite (2 bytes) and the classical key (32) of a, the post-quantum key of b
    let mixed = SignerPublic::from_bytes(&[&of_a[..34], &of_b[34..]].concat()).unwrap();
    let id = mixed.id();
    let st = Statement {
        role: Role::Payments,
        generation: 1,
        key: mixed,
        not_before: at(0),
        not_after: None,
        name: super::name("two halves"),
    };
    let mut d = Directory::new();
    d.add_cert(&double, at(NOW), cert(st, "g1", &g1)).unwrap();
    assert!(d.check(Role::Payments, &id, at(NOW)).is_ok());
    for (label, half_owner) in [("the classical key's", &a), ("the other's", &b)] {
        let sig = half_owner.sign(&DOMAIN, MSG).unwrap();
        assert_eq!(
            d.verify(Role::Payments, &id, at(NOW), &DOMAIN, MSG, &sig)
                .unwrap_err(),
            KeyRefusal::BadSignature,
            "{label}"
        );
    }
}

/// One signature of two is no signature: a set without its classical or without its post-quantum signature
/// cannot be made at all, and one whose half is spoiled does not verify, neither the voucher's under a
/// certificate nor the role key's under a message.
#[test]
fn x5_one_signature_of_two_is_refused() {
    let (g1, _g2, double) = maps();
    let key = signer(0x70);
    let good = cert(
        statement(Role::Payments, 1, &key, 0, None, "payments"),
        "g1",
        &g1,
    );
    let mut d = Directory::new();
    d.add_cert(&double, at(NOW), good.clone()).unwrap();
    let sig = key.sign(&DOMAIN, MSG).unwrap();
    d.verify(Role::Payments, &key.key_id(), at(NOW), &DOMAIN, MSG, &sig)
        .unwrap();

    for left in [0, 1] {
        for set in [&good.sig, &sig] {
            assert_eq!(
                SignatureSet::from_bytes(&half_of(set, left)),
                Err(azlin_regbase::SetError::Missing),
                "only signature {left} is there"
            );
        }
    }
    for (label, byte) in [("classical", 60), ("post-quantum", 200)] {
        let half_wrong = Cert {
            sig: with_flipped(&good.sig, byte),
            ..good.clone()
        };
        assert_eq!(
            Directory::new().add_cert(&double, at(NOW), half_wrong),
            Err(CertRefusal::BadVoucherSignature),
            "the voucher's {label} signature is wrong"
        );
        assert_eq!(
            d.verify(
                Role::Payments,
                &key.key_id(),
                at(NOW),
                &DOMAIN,
                MSG,
                &with_flipped(&sig, byte)
            )
            .unwrap_err(),
            KeyRefusal::BadSignature,
            "the {label} signature is wrong"
        );
    }
}
