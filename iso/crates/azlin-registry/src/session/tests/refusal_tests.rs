//! S9B-20 `refusal_table`: every `RefreshRefusal` variant has the status and the reason word of the
//! table of the brief's section 4 (DRIFT D-10), the words are unique, and every status named is a
//! row of planning/architecture.md section 2.5.

use std::collections::BTreeSet;

use azlin_regbase::{ClientVersion, RefusalWord};

use crate::apply::{refusal_defects, Class, Code, Refusal};
use crate::session::RefreshRefusal;

use super::support::{day, stamp, table_block, tables};

/// Every variant (the two shapes of `DevicePending` both).
fn every_variant() -> Vec<RefreshRefusal> {
    vec![
        RefreshRefusal::Unauthorized,
        RefreshRefusal::TokenReuse,
        RefreshRefusal::CredentialsRevoked,
        RefreshRefusal::DevicePending {
            hold_until: Some(stamp(1_800_000_000)),
        },
        RefreshRefusal::DevicePending { hold_until: None },
        RefreshRefusal::AccountLocked,
        RefreshRefusal::AccountBanned { until: day(3) },
        RefreshRefusal::ClientTooOld {
            min: ClientVersion::new(1, 2, 3),
        },
        RefreshRefusal::SsoRequired,
        RefreshRefusal::SsoStale,
        RefreshRefusal::AppExpired,
        RefreshRefusal::AppNotActive,
    ]
}

/// The table of the brief, one row per variant. There is no wildcard: a variant added to the enum
/// does not compile here until it has its row.
fn table(refusal: &RefreshRefusal) -> (Code, &'static str, bool) {
    match refusal {
        RefreshRefusal::Unauthorized => (Code::Forbidden, "unauthorized", true),
        RefreshRefusal::TokenReuse => (Code::Revoked, "token_reuse", false),
        RefreshRefusal::CredentialsRevoked => (Code::Revoked, "credentials_revoked", true),
        RefreshRefusal::DevicePending { .. } => (Code::RetryAfter, "device_pending", true),
        RefreshRefusal::AccountLocked => (Code::Locked, "account_locked", true),
        RefreshRefusal::AccountBanned { .. } => (Code::Locked, "account_banned", true),
        RefreshRefusal::ClientTooOld { .. } => (Code::ClientTooOld, "client_too_old", true),
        RefreshRefusal::SsoRequired => (Code::Forbidden, "sso_required", true),
        RefreshRefusal::SsoStale => (Code::Forbidden, "sso_stale", true),
        RefreshRefusal::AppExpired => (Code::Revoked, "app_expired", true),
        RefreshRefusal::AppNotActive => (Code::Revoked, "app_not_active", true),
    }
}

/// S9B-20: each variant has its code, its word and its spent flag; the word of the trait is the
/// typed word's spelling; only the reuse spent the token.
#[test]
fn s9b_20_refusal_table() {
    for refusal in every_variant() {
        let (code, word, spent_nothing) = table(&refusal);
        assert_eq!(refusal.code(), code, "{refusal:?}");
        assert_eq!(refusal.reason(), word, "{refusal:?}");
        assert_eq!(refusal.word().as_str(), word, "{refusal:?}");
        assert_eq!(refusal.spent_nothing(), spent_nothing, "{refusal:?}");
        assert!(refusal_defects(&refusal).is_empty(), "{refusal:?}");
    }
    let spent: Vec<RefreshRefusal> = every_variant()
        .into_iter()
        .filter(|refusal| !refusal.spent_nothing())
        .collect();
    assert_eq!(
        spent,
        vec![RefreshRefusal::TokenReuse],
        "only a reuse spends the token"
    );
}

/// The reason words are unique and are exactly the closed set of azlin-regbase that the client crate
/// reads: no variant without a word, no word without a variant.
#[test]
fn s9b_20_the_words_are_unique_and_are_the_closed_set() {
    let variants = every_variant();
    let words: Vec<&str> = variants.iter().map(|refusal| refusal.reason()).collect();
    let unique: BTreeSet<&str> = words.iter().copied().collect();
    assert_eq!(unique.len(), 11, "eleven refusals, eleven words: {words:?}");
    let closed: BTreeSet<&str> = RefusalWord::ALL.iter().map(|word| word.as_str()).collect();
    assert_eq!(unique, closed);
    for word in RefusalWord::ALL {
        assert_eq!(word.as_str().parse::<RefusalWord>(), Ok(*word));
    }
}

/// Every code named is a status of section 2.5 with the class the plan gives it, and a row of the
/// plan's table when the plan is present.
#[test]
fn s9b_20_every_code_is_a_row_of_section_2_5() {
    let named: BTreeSet<Code> = every_variant()
        .iter()
        .map(|refusal| refusal.code())
        .collect();
    assert_eq!(
        named,
        BTreeSet::from([
            Code::Forbidden,
            Code::Revoked,
            Code::RetryAfter,
            Code::Locked,
            Code::ClientTooOld
        ])
    );
    for code in &named {
        assert_eq!(Code::from_name(code.name()), Some(*code));
        assert!(Code::ALL.contains(code));
    }
    assert_eq!(Code::Forbidden.class(), Some(Class::Fatal));
    assert_eq!(Code::Revoked.class(), Some(Class::Fatal));
    assert_eq!(Code::RetryAfter.class(), Some(Class::After));
    assert_eq!(Code::Locked.class(), Some(Class::Fatal));
    assert_eq!(Code::ClientTooOld.class(), Some(Class::Fatal));

    let Some(tables) = tables() else { return };
    let mut rows: Vec<String> = Vec::new();
    let mut in_table = false;
    for line in &table_block(&tables, "### 2.5 table: the status codes") {
        if line.starts_with("| Status | Class | The client |") {
            in_table = true;
            continue;
        }
        if !in_table {
            continue;
        }
        if !line.starts_with('|') {
            break;
        }
        if line.starts_with("|---") {
            continue;
        }
        let first = line.trim_matches('|').split('|').next().unwrap_or("");
        rows.extend(
            first
                .split(',')
                .map(|name| name.trim().trim_matches('`').to_string()),
        );
    }
    assert!(rows.len() >= 16, "the status table of 2.5: {rows:?}");
    for code in &named {
        assert!(
            rows.iter().any(|row| row == code.name()),
            "{} is not a row of section 2.5: {rows:?}",
            code.name()
        );
    }
}
