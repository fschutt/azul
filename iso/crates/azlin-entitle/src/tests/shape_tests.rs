//! N1 and N21: the draft has exactly the fields of 5.11 and of S9e's claims, and no type of the crate names a payer.

use std::collections::BTreeSet;

use super::*;
use crate::{
    Applied, DailyPage, DrainReport, Effect, Enqueued, EntState, EntitlementDraft, FastForward,
    HandedOver, MemOutbox, OutboxConfig, OutboxStore, PendingReversals, Queued, SeenIds,
    SignedEntitlement, Skipped, KNOWN_FEATURES,
};

/// The field names of `azlin_creds::EntitlementClaims` as S9e's brief publishes them (section 4), in its order. The draft
/// "keeps exactly the fields" of it (COMMON-W1R R10, conflict C-03).
const S9E_CLAIMS: [&str; 11] = [
    "account",
    "kind",
    "seats",
    "quota",
    "retention",
    "features",
    "period_until",
    "state",
    "regions_allowed",
    "issued_at",
    "version",
];

/// The words that name a payer (D37): no field of any type of this crate is called one of them.
const PAYER_WORDS: [&str; 12] = [
    "email",
    "name",
    "address",
    "ip",
    "payer",
    "customer",
    "card",
    "iban",
    "payment_ref",
    "provider_id",
    "checkout",
    "mandate",
];

fn sample() -> EntitlementDraft {
    EntitlementDraft {
        account: acct(1),
        kind: Kind::Family,
        seats: 5,
        quota: ByteSize::gb(2_000),
        retention: Days::new(60),
        features: Features::new(["team"]).unwrap(),
        period_until: Some(day(2000)),
        state: EntState::Active,
        regions_allowed: Regions::new([1, 2]).unwrap(),
        issued_at: day(1500),
        version: 3,
    }
}

/// The names of the draft's fields as the compiler sees them: the macro destructures the struct exhaustively, so a
/// field added or removed breaks the build of this test, and `stringify!` turns each identifier into its name.
macro_rules! draft_field_names {
    ($d:expr) => {{
        let EntitlementDraft {
            account,
            kind,
            seats,
            quota,
            retention,
            features,
            period_until,
            state,
            regions_allowed,
            issued_at,
            version,
        } = $d;
        let _ = (
            account,
            kind,
            seats,
            quota,
            retention,
            features,
            period_until,
            state,
            regions_allowed,
            issued_at,
            version,
        );
        [
            stringify!(account),
            stringify!(kind),
            stringify!(seats),
            stringify!(quota),
            stringify!(retention),
            stringify!(features),
            stringify!(period_until),
            stringify!(state),
            stringify!(regions_allowed),
            stringify!(issued_at),
            stringify!(version),
        ]
    }};
}

#[test]
fn draft_fields_equal_s9e_claims() {
    let names = draft_field_names!(sample());
    assert_eq!(
        names, S9E_CLAIMS,
        "the draft keeps exactly the fields of azlin_creds::EntitlementClaims, in its order"
    );
    assert_eq!(EntitlementDraft::FIELDS, S9E_CLAIMS);
}

/// The plan's text (5.11), found as COMMON-W1R R7 says: the environment variable `AZLIN_PLAN_MD`, else the repository's
/// own file. Absent: `SKIPPED` and a pass, unless the variable is set (then absence is a failure).
fn plan_text() -> Option<String> {
    let set = std::env::var_os("AZLIN_PLAN_MD");
    let path = match &set {
        Some(path) => std::path::PathBuf::from(path),
        None => std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../planning/architecture.md"),
    };
    match std::fs::read_to_string(&path) {
        Ok(text) => Some(text),
        Err(error) => {
            assert!(
                set.is_none(),
                "AZLIN_PLAN_MD is set but {} cannot be read: {error}",
                path.display()
            );
            println!("SKIPPED: plan not present");
            None
        }
    }
}

#[test]
fn n1_the_draft_has_exactly_the_fields_of_5_11() {
    // the plan's words, and the two the draft spells with a unit's type
    let plan_words: BTreeSet<&str> = [
        "account",
        "kind",
        "seats",
        "quota_bytes",
        "retention_days",
        "features",
        "period_until",
        "state",
        "regions_allowed",
        "issued_at",
    ]
    .into_iter()
    .collect();
    fn typed(word: &str) -> &str {
        match word {
            "quota_bytes" => "quota",
            "retention_days" => "retention",
            other => other,
        }
    }
    let mut want: BTreeSet<&str> = plan_words.iter().map(|w| typed(w)).collect();
    want.insert("version"); // 4.1 "the entitlement's version (the higher wins)": drift row X-DELTA-W1S13A-1
    let have: BTreeSet<&str> = draft_field_names!(sample()).into_iter().collect();
    assert_eq!(
        have, want,
        "the draft lists the plan's fields plus `version`, and no other"
    );
    assert!(
        have.iter().all(|f| !PAYER_WORDS.contains(f)),
        "no field names a payer"
    );

    // the plan itself says the same: the bullet of 5.11 lists exactly these words
    let Some(text) = plan_text() else { return };
    let start = text
        .find("**Entitlement v2**")
        .expect("5.11's Entitlement v2 bullet is gone: update plan.rs, draft.rs and this test");
    let rest = &text[start..];
    let bullet = &rest[..rest.find("\n- ").unwrap_or(rest.len())];
    let quoted: BTreeSet<&str> = bullet
        .split('`')
        .skip(1)
        .step_by(2)
        .filter(|word| !matches!(*word, "azlin-entitlement-v2" | "entitlement_put"))
        .collect();
    assert_eq!(
        quoted, plan_words,
        "5.11 lists the fields of the entitlement: {bullet}"
    );
    for feature in KNOWN_FEATURES {
        assert!(bullet.contains(feature), "5.11 names the feature {feature}");
    }
}

/// Fails when `fields` of `strukt` hold a word that names a payer.
fn clean(strukt: &str, fields: &[&str]) {
    for field in fields {
        assert!(
            !PAYER_WORDS.contains(field),
            "{strukt}.{field} names a payer (D37)"
        );
    }
}

#[test]
fn n21_no_payer_anywhere() {
    // every public struct and struct-like variant of the crate, built by literal: a field added or removed breaks this
    // test, and the hand-kept list beside each literal is what is checked
    let draft = sample();
    clean("EntitlementDraft", &draft_field_names!(draft.clone()));

    let facts = PlanFacts {
        kind: Kind::Team,
        seats: 1,
        quota: ByteSize::new(1),
        retention: Days::new(1),
        features: Features::default(),
        regions_allowed: Regions::default(),
    };
    clean(
        "PlanFacts",
        &[
            "kind",
            "seats",
            "quota",
            "retention",
            "features",
            "regions_allowed",
        ],
    );
    let _ = facts;

    let source = Source {
        id: eid(1),
        kind: SourceKind::Token,
    };
    clean("Source", &["id", "kind"]);

    let events = [
        Event::PeriodGranted {
            account: acct(1),
            tier: tier("P1"),
            days: Days::new(1),
            source,
        },
        Event::PeriodReduced {
            account: acct(1),
            days: Days::new(1),
            source,
            of: eid(2),
        },
        Event::TierChanged {
            account: acct(1),
            tier: tier("P1"),
            source,
        },
        Event::Invited {
            account: acct(1),
            tier: tier("P1"),
            until: None,
        },
    ];
    clean("PeriodGranted", &["account", "tier", "days", "source"]);
    clean("PeriodReduced", &["account", "days", "source", "of"]);
    clean("TierChanged", &["account", "tier", "source"]);
    clean("Invited", &["account", "tier", "until"]);
    assert_eq!(events.len(), 4);

    let state = AccountState {
        rev: 0,
        tier: None,
        period_until: None,
        version: 0,
        last_issued: None,
        handed_over: 0,
        seen: SeenIds::new(),
        pending: PendingReversals::new(),
    };
    clean(
        "AccountState",
        &[
            "rev",
            "tier",
            "period_until",
            "version",
            "last_issued",
            "handed_over",
            "seen",
            "pending",
        ],
    );
    let _ = state;

    let applied = Applied {
        draft: None,
        effect: Effect::Applied,
    };
    clean("Applied", &["draft", "effect"]);
    let _ = applied;

    let signed = SignedEntitlement {
        account: acct(1),
        version: 1,
        issued_at: day(1),
        bytes: vec![1, 2, 3],
        key: signer(1).key_id(),
        sig: crate::sim::fast_signature(&[1, 2, 3]),
    };
    clean(
        "SignedEntitlement",
        &["account", "version", "issued_at", "bytes", "key", "sig"],
    );

    let config = OutboxConfig {
        base: azlin_proto::units::Secs::new(5),
        max: azlin_proto::units::Secs::new(60),
        max_items: 1,
        max_attempts_before_page: 1,
    };
    clean(
        "OutboxConfig",
        &["base", "max", "max_items", "max_attempts_before_page"],
    );
    let _ = config;

    let queued = Queued {
        entitlement: signed.clone(),
        attempts: 0,
        next_at: secs(0),
    };
    clean("Queued", &["entitlement", "attempts", "next_at"]);

    let page = DailyPage {
        drafts: vec![],
        next: None,
        skipped: vec![],
    };
    clean("DailyPage", &["drafts", "next", "skipped"]);
    let skipped = Skipped {
        account: acct(1),
        why: crate::LedgerError::UnknownTier,
    };
    clean("Skipped", &["account", "why"]);
    let _ = (page, skipped);

    let ff = FastForward {
        account: acct(1),
        current: 1,
    };
    clean("FastForward", &["account", "current"]);
    let report = DrainReport {
        sent: 0,
        done: 0,
        retry: 0,
        fast_forward: vec![ff],
        pages: vec![],
    };
    clean(
        "DrainReport",
        &["sent", "done", "retry", "fast_forward", "pages"],
    );
    let _ = report;
    let handed = HandedOver {
        enqueued: Enqueued::Queued,
        marked: Ok(()),
    };
    clean("HandedOver", &["enqueued", "marked"]);
    let _ = handed;

    // the crate's own source: no public field of any type is named like a payer
    let code = azlin_proto::pins::gate::code;
    let sources = [
        code(include_str!("../ids.rs")),
        code(include_str!("../plan.rs")),
        code(include_str!("../draft.rs")),
        code(include_str!("../store.rs")),
        code(include_str!("../ledger.rs")),
        code(include_str!("../daily.rs")),
        code(include_str!("../sign.rs")),
        code(include_str!("../outbox.rs")),
        code(include_str!("../service.rs")),
    ];
    for source in sources {
        for line in source.lines() {
            let line = line.trim_start();
            let Some(rest) = line.strip_prefix("pub ") else {
                continue;
            };
            let Some((word, _)) = rest.split_once(':') else {
                continue;
            };
            if !word.contains(' ') && !word.contains('(') {
                assert!(
                    !PAYER_WORDS.contains(&word),
                    "a public field named {word}: {line}"
                );
            }
        }
    }

    // Debug of a ledger and of an outbox item prints no key material and no signature bytes
    let book = book();
    let l = ledger(&book);
    let shown = format!("{l:?}");
    assert!(!shown.contains("seed") && !shown.contains("sig"), "{shown}");
    let shown = format!("{queued:?}");
    assert!(
        !shown.contains(&azlin_keycert::signature_text(&signed.sig)),
        "{shown}"
    );
    assert!(
        !shown.contains(&azlin_proto::hex(signed.sig.as_bytes())),
        "{shown}"
    );
    assert!(
        !shown.contains("[1, 2, 3]"),
        "the signed bytes are not printed: {shown}"
    );
    let shown = format!("{signed:?}");
    assert!(shown.contains("<3 bytes>"), "{shown}");
    let outbox = crate::Outbox::new(MemOutbox::new(), OutboxConfig::default()).unwrap();
    let shown = format!("{outbox:?}");
    assert!(!shown.contains("seed") && !shown.contains("sig"), "{shown}");
    let _ = outbox.store().len();
}
