//! S9B-16 `prepare_hides_the_token` (QUALITY rule 26) and the refresh end to end through the types the
//! dispatcher uses: `prepare_refresh`, `apply_refresh`, `PendingToken::into_answer`, the token as a
//! frame of azlin-creds, presented again.

use azlin_creds::{FamilyToken, RefreshFrom, RefreshRequest as WireRequest};
use azlin_keys::{EntropyError, Secret};
use azlin_regbase::{ClientVersion, FamilyId, MemberId, ProofPurpose, Way};
use azlin_seams::RestoreEpoch;
use zeroize::{Zeroize, ZeroizeOnDrop};

use crate::rows::ProofOnConnection;
use crate::session::token::TOKEN_TEXT_LEN;
use crate::session::{
    apply_refresh, parse_token, prepare_refresh, token_hash, AnswerError, DeviceProof,
    PendingToken, PrepareError, Prepared, RefreshAnswer, RefreshOutcome, RefreshRefusal,
    RefreshRequest, RefreshSubject, Token,
};
use crate::testkit::{connection, key_proof, Fixture};

use super::support::{
    add_app, app_proof, commit, day, device_proof, give_device_key, grant_of, key_of, refusal_of,
    FailsAfter, SeededEntropy, SCENARIO_NOW,
};

const NOW: u64 = SCENARIO_NOW;

/// A request of the fixture's device that presents the token with this secret.
fn token_request(fx: &Fixture, family: FamilyId, secret: &Secret<32>) -> RefreshRequest {
    RefreshRequest {
        wire: WireRequest {
            account: fx.account,
            from: RefreshFrom::WithoutKey {
                device: fx.device,
                token: FamilyToken::new(family, secret.duplicate()),
            },
            client: ClientVersion::new(1, 0, 0),
        },
        exporter: connection(1),
        restores: RestoreEpoch::ZERO,
        sso: None,
        attestation: None,
    }
}

fn key_request(fx: &Fixture, shown: ProofOnConnection) -> RefreshRequest {
    RefreshRequest {
        wire: WireRequest {
            account: fx.account,
            from: RefreshFrom::Device {
                device: fx.device,
                proof: shown.proof,
            },
            client: ClientVersion::new(1, 0, 0),
        },
        exporter: shown.exporter,
        restores: RestoreEpoch::ZERO,
        sso: None,
        attestation: None,
    }
}

fn app_request(fx: &Fixture, member: MemberId, shown: ProofOnConnection) -> RefreshRequest {
    RefreshRequest {
        wire: WireRequest {
            account: fx.account,
            from: RefreshFrom::App {
                member,
                proof: shown.proof,
            },
            client: ClientVersion::new(1, 0, 0),
        },
        exporter: shown.exporter,
        restores: RestoreEpoch::ZERO,
        sso: None,
        attestation: None,
    }
}

/// The text of an answer's token (the buffer is wiped on drop; the test copies it out).
fn text_of(token: &Token) -> String {
    let text = token.text();
    std::str::from_utf8(text.expose()).unwrap().to_string()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// S9B-16 `prepare_hides_the_token`: with a seeded source `prepare_refresh` returns a command that
/// names the family and the hash of the presented secret, carries the HASH of the new token and no
/// byte of either secret in any `Debug` of anything it returns, and the new token's hash is the one
/// derivation (`token_hash` of the token that leaves in the answer).
#[test]
fn s9b_16_prepare_hides_the_token() {
    let mut fx = Fixture::personal();
    let mut entropy = SeededEntropy::new(0x16);
    let presented = fx.token.secret.duplicate();
    let prepared =
        prepare_refresh(&mut entropy, token_request(&fx, fx.family, &presented)).unwrap();
    assert_eq!(
        prepared.cmd.subject,
        RefreshSubject::Device {
            device: fx.device,
            proof: DeviceProof::Token {
                family: fx.family,
                hash: fx.token.hash
            }
        }
    );
    assert_eq!(prepared.cmd.account, fx.account);
    assert!(prepared.cmd.new_hash.is_some() && prepared.cmd.new_family.is_none());
    assert!(prepared.pending.is_some());
    assert_eq!(prepared.cmd.client, ClientVersion::new(1, 0, 0));

    // the new token leaves only through the answer
    let Prepared { cmd, pending } = prepared;
    let applied = apply_refresh(&fx.reg, &fx.ctx(7, NOW), &cmd).unwrap();
    let grant = grant_of(&applied).clone();
    let shown_before_the_answer = format!("{cmd:?} {cmd:#?} {pending:?} {grant:?}");
    let answer = pending.unwrap().into_answer(grant).unwrap();
    let text = text_of(&answer.token);
    let (family, secret) = parse_token(&text).unwrap();
    assert_eq!(family, fx.family);
    assert_eq!(
        Some(token_hash(&secret)),
        cmd.new_hash,
        "the command carries the hash of the token that leaves"
    );

    // no byte of either secret is in any Debug: base64, hex or the decimal bytes of a derived array
    let new_secret_text = &text[TOKEN_TEXT_LEN - 43..];
    let old_text = text_of(&Token::new(fx.family, fx.token.secret.duplicate()));
    let old_secret_text = &old_text[TOKEN_TEXT_LEN - 43..];
    let shown = format!(
        "{shown_before_the_answer} {answer:?} {:?} {:#?}",
        answer.token, answer
    );
    for leak in [new_secret_text, old_secret_text] {
        assert!(!shown.contains(leak), "{leak} is in the Debug text");
    }
    assert!(!shown.contains(&hex(fx.token.secret.expose())));
    assert!(shown.contains("***"), "{shown}");
    assert_eq!(
        format!("{:?}", cmd.new_hash.unwrap()).len(),
        "TokenHash(00000000..)".len(),
        "a hash prints four bytes"
    );
    commit(&mut fx, &applied);
}

/// S9B-16: the witnesses have no `Clone`, no `Default` and no `From<&str>` (the compile_fail doctests of
/// the module, each with its control), print `***`, and are wiped: the types are `ZeroizeOnDrop`, and a
/// zeroized pending token leaves as a token of 43 zero characters.
#[test]
fn s9b_16_the_pending_token_is_wiped() {
    fn wiped_on_drop<T: ZeroizeOnDrop>() {}
    wiped_on_drop::<PendingToken>();

    let fx = Fixture::personal();
    let mut entropy = SeededEntropy::new(0x1616);
    let prepared = prepare_refresh(
        &mut entropy,
        token_request(&fx, fx.family, &fx.token.secret),
    )
    .unwrap();
    let applied = apply_refresh(&fx.reg, &fx.ctx(7, NOW), &prepared.cmd).unwrap();
    let mut pending = prepared.pending.unwrap();
    assert_eq!(format!("{pending:?}"), "PendingToken(***)");
    pending.zeroize();
    let answer = pending.into_answer(grant_of(&applied).clone()).unwrap();
    let text = text_of(&answer.token);
    assert_eq!(
        &text[TOKEN_TEXT_LEN - 43..],
        "A".repeat(43),
        "a wiped secret is zeroes"
    );
}

/// The same seed gives the same command; another seed another one (a token, a nonce).
#[test]
fn s9b_16_prepare_is_deterministic_per_seed() {
    let fx = Fixture::personal();
    let make = |seed: u64| {
        let mut entropy = SeededEntropy::new(seed);
        prepare_refresh(
            &mut entropy,
            token_request(&fx, fx.family, &fx.token.secret),
        )
        .unwrap()
        .cmd
    };
    assert_eq!(make(5), make(5));
    let (a, b) = (make(5), make(6));
    assert_ne!(a.new_hash, b.new_hash);
    assert_ne!(a.nonce, b.nonce);

    // the id of a new family is drawn too (a device key): another seed, another id, never zeroes
    let mut keyed = Fixture::personal();
    let key = key_of(0x64);
    let device = keyed.device;
    give_device_key(&mut keyed, device, &key);
    let proof = device_proof(&keyed, device, &key, 0x96);
    let family_of = |seed: u64| {
        prepare_refresh(
            &mut SeededEntropy::new(seed),
            key_request(&keyed, proof.clone()),
        )
        .unwrap()
        .cmd
        .new_family
        .unwrap()
    };
    assert_eq!(family_of(5), family_of(5));
    assert_ne!(family_of(5), family_of(6));
    assert_ne!(family_of(5), FamilyId::from_bytes([0; 16]));
}

/// A failed draw is `PrepareError::Entropy` and nothing is returned: no token of zeroes, no half-made
/// command. The draws are the new secret, the nonce and (a device key) the family id, in that order.
#[test]
fn s9b_16_a_failing_entropy_is_an_error_never_a_zero_token() {
    let mut fx = Fixture::personal();
    let key = key_of(0x61);
    let device = fx.device;
    give_device_key(&mut fx, device, &key);
    let proof = device_proof(&fx, device, &key, 0x91);
    let member = add_app(
        &mut fx,
        &key,
        day(30),
        crate::rows::MemberState::Active,
        None,
    );
    let app = app_proof(&fx, member, &key, 0x92);

    let by_token = |entropy: &mut FailsAfter| {
        prepare_refresh(entropy, token_request(&fx, fx.family, &fx.token.secret))
    };
    let by_key =
        |entropy: &mut FailsAfter| prepare_refresh(entropy, key_request(&fx, proof.clone()));
    let by_app =
        |entropy: &mut FailsAfter| prepare_refresh(entropy, app_request(&fx, member, app.clone()));
    let exhausted = PrepareError::Entropy(EntropyError::Exhausted);

    // a token proof draws twice (the secret, the nonce)
    assert_eq!(by_token(&mut FailsAfter::new(0)).unwrap_err(), exhausted);
    assert_eq!(by_token(&mut FailsAfter::new(1)).unwrap_err(), exhausted);
    assert!(by_token(&mut FailsAfter::new(2)).is_ok());
    // a key proof draws three times (and the family id is drawn for it)
    assert_eq!(by_key(&mut FailsAfter::new(2)).unwrap_err(), exhausted);
    let prepared = by_key(&mut FailsAfter::new(3)).unwrap();
    assert!(
        prepared.cmd.new_family.is_some()
            && prepared.cmd.new_hash.is_some()
            && prepared.pending.is_some()
    );
    // an app principal draws once (the nonce)
    assert_eq!(by_app(&mut FailsAfter::new(0)).unwrap_err(), exhausted);
    let prepared = by_app(&mut FailsAfter::new(1)).unwrap();
    assert!(
        prepared.pending.is_none()
            && prepared.cmd.new_hash.is_none()
            && prepared.cmd.new_family.is_none()
    );
}

/// Somebody with his recovery code: the command names the way and the connection, nothing rotates, and the
/// registry, which has no key of a way yet, refuses.
#[test]
fn a_recovery_way_is_refused_while_the_registry_knows_no_ways() {
    let fx = Fixture::personal();
    let key = key_of(0x66);
    let shown = key_proof(
        ProofPurpose::Recovery,
        &fx.account,
        fx.owner.as_bytes(),
        0x95,
        &key,
    );
    let request = RefreshRequest {
        wire: WireRequest {
            account: fx.account,
            from: RefreshFrom::Recovering {
                member: fx.owner,
                way: Way::Code,
                signatures: shown.proof.signature.clone(),
            },
            client: ClientVersion::new(1, 0, 0),
        },
        exporter: shown.exporter.clone(),
        restores: RestoreEpoch::ZERO,
        sso: None,
        attestation: None,
    };
    let prepared = prepare_refresh(&mut SeededEntropy::new(3), request).unwrap();
    assert_eq!(
        prepared.cmd.subject,
        RefreshSubject::Recovering {
            member: fx.owner,
            way: Way::Code,
            proof: shown,
        }
    );
    assert!(prepared.pending.is_none() && prepared.cmd.new_family.is_none());
    let applied = apply_refresh(&fx.reg, &fx.ctx(7, NOW), &prepared.cmd).unwrap();
    assert_eq!(refusal_of(&applied), RefreshRefusal::Unauthorized);
}

/// The token's family is the family the GRANT names: the one a key proof continued, or the new one it
/// made (the leader drew an id it may not use). An app's grant names none and cannot take a token.
#[test]
fn s9b_16_the_answer_names_the_family_the_grant_names() {
    // a key proof that continues the live family: the token is that family's
    let mut fx = Fixture::personal();
    let key = key_of(0x62);
    let device = fx.device;
    give_device_key(&mut fx, device, &key);
    let proof = device_proof(&fx, device, &key, 0x93);
    let prepared = prepare_refresh(&mut SeededEntropy::new(1), key_request(&fx, proof)).unwrap();
    let drawn = prepared.cmd.new_family.unwrap();
    let applied = apply_refresh(&fx.reg, &fx.ctx(7, NOW), &prepared.cmd).unwrap();
    let answer = prepared
        .pending
        .unwrap()
        .into_answer(grant_of(&applied).clone())
        .unwrap();
    assert_eq!(answer.token.family(), fx.family, "the live family went on");
    assert_ne!(answer.token.family(), drawn);
    let (_, secret) = parse_token(&text_of(&answer.token)).unwrap();
    assert_eq!(Some(token_hash(&secret)), prepared.cmd.new_hash);

    // no live family: the new one, with the id the leader drew
    let mut fx = Fixture::personal();
    give_device_key(&mut fx, device, &key);
    let family_id = fx.family;
    super::support::edit_family(&mut fx, family_id, |row| {
        *row = crate::family::revoke(row, day(1), crate::rows::RevokeReason::Reuse);
    });
    let proof = device_proof(&fx, device, &key, 0x94);
    let prepared = prepare_refresh(&mut SeededEntropy::new(2), key_request(&fx, proof)).unwrap();
    let drawn = prepared.cmd.new_family.unwrap();
    let applied = apply_refresh(&fx.reg, &fx.ctx(7, NOW), &prepared.cmd).unwrap();
    let answer = prepared
        .pending
        .unwrap()
        .into_answer(grant_of(&applied).clone())
        .unwrap();
    assert_eq!(answer.token.family(), drawn);

    // an app's grant names no family: a pending token cannot be paired with it
    let mut fx = Fixture::personal();
    let app_key = key_of(0x63);
    let member = add_app(
        &mut fx,
        &app_key,
        day(30),
        crate::rows::MemberState::Active,
        None,
    );
    let app_grant = {
        let proof = app_proof(&fx, member, &app_key, 0x95);
        let prepared =
            prepare_refresh(&mut SeededEntropy::new(3), app_request(&fx, member, proof)).unwrap();
        let applied = apply_refresh(&fx.reg, &fx.ctx(7, NOW), &prepared.cmd).unwrap();
        grant_of(&applied).clone()
    };
    let token_prepared = prepare_refresh(
        &mut SeededEntropy::new(4),
        token_request(&fx, fx.family, &fx.token.secret),
    )
    .unwrap();
    assert_eq!(
        token_prepared
            .pending
            .unwrap()
            .into_answer(app_grant)
            .unwrap_err(),
        AnswerError::NoFamily
    );
}

/// S9B-03 through the types the dispatcher uses: T1 grants T2 (as a frame of azlin-creds), the answer
/// is lost, T1 asks again and is answered with T3, the device then uses T3; the lost T2 is a reuse.
#[test]
fn s9b_03_a_lost_answer_end_to_end_through_the_wire_types() {
    let mut fx = Fixture::personal();
    let mut entropy = SeededEntropy::new(0x303);
    let family = fx.family;

    let refresh =
        |fx: &Fixture, entropy: &mut SeededEntropy, secret: &Secret<32>, unix: u64, index: u64| {
            let prepared = prepare_refresh(entropy, token_request(fx, family, secret)).unwrap();
            let applied = apply_refresh(&fx.reg, &fx.ctx(index, unix), &prepared.cmd).unwrap();
            (prepared, applied)
        };

    // 1: T1 -> T2
    let (prepared, applied) = refresh(&fx, &mut entropy, &fx.token.secret, NOW, 1);
    let answer1: RefreshAnswer = prepared
        .pending
        .unwrap()
        .into_answer(grant_of(&applied).clone())
        .unwrap();
    commit(&mut fx, &applied);
    let t2 = answer1.token.into_family_token();
    assert_eq!(t2.family(), family);

    // the answer was lost: T1 again -> T3
    let (prepared, applied) = refresh(&fx, &mut entropy, &fx.token.secret, NOW + 5, 2);
    assert!(
        matches!(applied.reply, RefreshOutcome::Granted(_)),
        "a lost answer, not a reuse"
    );
    let answer2 = prepared
        .pending
        .unwrap()
        .into_answer(grant_of(&applied).clone())
        .unwrap();
    commit(&mut fx, &applied);
    let t3 = answer2.token.into_family_token();

    // the device uses T3 (presented as the frame carries it)
    let (prepared, applied) = refresh(&fx, &mut entropy, t3.secret(), NOW + 10, 3);
    let answer3 = prepared
        .pending
        .unwrap()
        .into_answer(grant_of(&applied).clone())
        .unwrap();
    assert_eq!(
        grant_of(&applied).generation,
        Some(azlin_regbase::Generation::new(3))
    );
    commit(&mut fx, &applied);
    assert_eq!(answer3.token.family(), family);

    // the lost T2 is spent: whoever has it caused a reuse
    let (_, applied) = refresh(&fx, &mut entropy, t2.secret(), NOW + 20, 4);
    assert_eq!(refusal_of(&applied), RefreshRefusal::TokenReuse);
    assert!(!applied.changes.is_empty());
    // and T1, the oldest of all, is one too
    let (_, applied) = refresh(&fx, &mut entropy, &fx.token.secret, NOW + 20, 5);
    assert_eq!(refusal_of(&applied), RefreshRefusal::TokenReuse);
}
