//! The typed limits (planning/architecture.md 2.5 "Limits", the table in planning/tables.md): the defaults
//! are the table's, a set of limits is read whole or refused, and a request over a limit is answered with the
//! status the plan names.

use azlin_contract::native::{LimitId, Status};

use crate::contract4::limits::{default_number, Limits, LimitsError};
use crate::units::ByteSize;

#[test]
fn the_typed_defaults_are_the_tables_defaults_for_every_limit() {
    let limits = Limits::defaults();
    for id in LimitId::ALL {
        assert_eq!(
            limits.number(*id),
            default_number(*id),
            "{}",
            id.doc_label()
        );
    }
    assert_eq!(limits.request_header_max, ByteSize::kib(16));
    assert_eq!(limits.log_append_record_max, ByteSize::kib(64));
    assert_eq!(limits.uncompacted_log_max, ByteSize::gib(1));
    assert_eq!(limits.bytes_in_flight_per_connection_max, ByteSize::mib(64));
}

#[test]
fn a_set_of_limits_is_read_whole_and_a_missing_or_zero_one_is_refused() {
    let defaults = Limits::defaults();
    assert_eq!(
        Limits::from_numbers(|id| Some(defaults.number(id))),
        Ok(defaults)
    );
    for id in LimitId::ALL {
        let without = Limits::from_numbers(|other| (other != *id).then(|| defaults.number(other)));
        assert_eq!(
            without,
            Err(LimitsError::Missing(*id)),
            "{}",
            id.doc_label()
        );
        let zero = Limits::from_numbers(|other| {
            Some(if other == *id {
                0
            } else {
                defaults.number(other)
            })
        });
        assert_eq!(zero, Err(LimitsError::Zero(*id)), "{}", id.doc_label());
    }
}

#[test]
fn a_request_over_a_limit_gets_the_status_of_the_plans_table() {
    let limits = Limits::defaults();
    // at the limit is within it; one over is refused
    assert_eq!(limits.refusal(LimitId::RequestHeader, 16 * 1024), None);
    assert_eq!(
        limits.refusal(LimitId::RequestHeader, 16 * 1024 + 1),
        Some(Status::BadRequest)
    );
    assert_eq!(
        limits.refusal(LimitId::LogAppendRecord, 64 * 1024 + 1),
        Some(Status::BadRequest)
    );
    assert_eq!(
        limits.refusal(LimitId::SpacesPerWatch, 20_001),
        Some(Status::BadRequest)
    );
    assert_eq!(
        limits.refusal(LimitId::ConnectionsPerDevice, 9),
        Some(Status::Overloaded)
    );
    assert_eq!(
        limits.refusal(LimitId::WatchStreamsPerNode, 50_001),
        Some(Status::Overloaded)
    );
    assert_eq!(
        limits.refusal(LimitId::OpenUploadSessionsPerDevice, 65),
        Some(Status::RetryAfter)
    );
    assert_eq!(
        limits.refusal(LimitId::UncompactedLogBytesPerAccount, (1 << 30) + 1),
        Some(Status::QuotaExceeded)
    );
    // the plan names no status where QUIC's flow control or the coalescing applies
    assert_eq!(limits.refusal(LimitId::OpenStreamsPerConnection, 257), None);
    assert_eq!(limits.refusal(LimitId::QueuedEventsPerWatcher, 2), None);
    // a node configured tighter refuses sooner
    let tight = Limits {
        request_header_max: ByteSize::kib(1),
        ..Limits::defaults()
    };
    assert_eq!(
        tight.refusal(LimitId::RequestHeader, 2048),
        Some(Status::BadRequest)
    );
}
