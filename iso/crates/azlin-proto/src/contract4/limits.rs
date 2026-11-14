//! The limits a node enforces, typed (planning/architecture.md 2.5 "Limits", 1.4 rule 4: "`hello` returns
//! them; the values come from the signed `node_config` and are read at start"). The numbers are
//! `azlin_contract::native`'s (the plan's table); this is their typed form for the units of the engine that
//! enforce them (S6 the protocol, S32 limits and error classes): sizes are [`ByteSize`], and every refusal
//! names its status.

use azlin_contract::native::{
    LimitId, LimitValue, Status, BYTES_IN_FLIGHT_MAX_BYTES, CONNECTIONS_PER_DEVICE,
    CONNECTIONS_PER_NODE, LOG_APPEND_RECORD_MAX_BYTES, OPEN_STREAMS_PER_CONNECTION,
    OPEN_UPLOAD_SESSIONS_PER_DEVICE, REQUEST_HEADER_MAX_BYTES, SPACES_PER_WATCH,
    UNCOMPACTED_LOG_MAX_BYTES, WATCH_STREAMS_PER_NODE,
};

use crate::units::ByteSize;

/// Why a set of limits is not one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LimitsError {
    /// A limit the plan's table has and the source did not give: there is no default for it.
    Missing(LimitId),
    /// A limit whose value is not a number of its kind (a size that is zero).
    Zero(LimitId),
}

/// The limits of a node: `hello` returns them, the signed `node_config` sets them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub connections_per_node: u64,
    pub connections_per_device: u64,
    pub open_streams_per_connection: u64,
    pub bytes_in_flight_per_connection_max: ByteSize,
    pub open_upload_sessions_per_device: u64,
    pub request_header_max: ByteSize,
    pub log_append_record_max: ByteSize,
    pub uncompacted_log_max: ByteSize,
    pub watch_streams_per_node: u64,
    pub spaces_per_watch: u64,
    /// "one per (space, kind)": the count per (space, kind), 1 by the plan.
    pub queued_events_per_space_kind: u64,
}

impl Limits {
    /// The plan's defaults (**est.**).
    #[must_use]
    pub const fn defaults() -> Limits {
        Limits {
            connections_per_node: CONNECTIONS_PER_NODE,
            connections_per_device: CONNECTIONS_PER_DEVICE,
            open_streams_per_connection: OPEN_STREAMS_PER_CONNECTION,
            bytes_in_flight_per_connection_max: ByteSize::new(BYTES_IN_FLIGHT_MAX_BYTES),
            open_upload_sessions_per_device: OPEN_UPLOAD_SESSIONS_PER_DEVICE,
            request_header_max: ByteSize::new(REQUEST_HEADER_MAX_BYTES),
            log_append_record_max: ByteSize::new(LOG_APPEND_RECORD_MAX_BYTES),
            uncompacted_log_max: ByteSize::new(UNCOMPACTED_LOG_MAX_BYTES),
            watch_streams_per_node: WATCH_STREAMS_PER_NODE,
            spaces_per_watch: SPACES_PER_WATCH,
            queued_events_per_space_kind: 1,
        }
    }

    /// The value of one limit as a number: a count, or a size in bytes.
    #[must_use]
    pub const fn number(&self, id: LimitId) -> u64 {
        match id {
            LimitId::ConnectionsPerNode => self.connections_per_node,
            LimitId::ConnectionsPerDevice => self.connections_per_device,
            LimitId::OpenStreamsPerConnection => self.open_streams_per_connection,
            LimitId::BytesInFlightPerConnection => self.bytes_in_flight_per_connection_max.get(),
            LimitId::OpenUploadSessionsPerDevice => self.open_upload_sessions_per_device,
            LimitId::RequestHeader => self.request_header_max.get(),
            LimitId::LogAppendRecord => self.log_append_record_max.get(),
            LimitId::UncompactedLogBytesPerAccount => self.uncompacted_log_max.get(),
            LimitId::WatchStreamsPerNode => self.watch_streams_per_node,
            LimitId::SpacesPerWatch => self.spaces_per_watch,
            LimitId::QueuedEventsPerWatcher => self.queued_events_per_space_kind,
        }
    }

    /// The limits a source gives (`hello`'s answer, the node's config): every one of the table, none
    /// defaulted, none zero.
    ///
    /// # Errors
    ///
    /// A limit the source lacks, or one that is zero.
    pub fn from_numbers(get: impl Fn(LimitId) -> Option<u64>) -> Result<Limits, LimitsError> {
        let need = |id: LimitId| -> Result<u64, LimitsError> {
            match get(id) {
                None => Err(LimitsError::Missing(id)),
                Some(0) => Err(LimitsError::Zero(id)),
                Some(n) => Ok(n),
            }
        };
        Ok(Limits {
            connections_per_node: need(LimitId::ConnectionsPerNode)?,
            connections_per_device: need(LimitId::ConnectionsPerDevice)?,
            open_streams_per_connection: need(LimitId::OpenStreamsPerConnection)?,
            bytes_in_flight_per_connection_max: ByteSize::new(need(
                LimitId::BytesInFlightPerConnection,
            )?),
            open_upload_sessions_per_device: need(LimitId::OpenUploadSessionsPerDevice)?,
            request_header_max: ByteSize::new(need(LimitId::RequestHeader)?),
            log_append_record_max: ByteSize::new(need(LimitId::LogAppendRecord)?),
            uncompacted_log_max: ByteSize::new(need(LimitId::UncompactedLogBytesPerAccount)?),
            watch_streams_per_node: need(LimitId::WatchStreamsPerNode)?,
            spaces_per_watch: need(LimitId::SpacesPerWatch)?,
            queued_events_per_space_kind: need(LimitId::QueuedEventsPerWatcher)?,
        })
    }

    /// The status a request gets for `value` against limit `id`: none when it is within the limit or the
    /// plan names no status for the limit (QUIC's own flow control, coalescing), else the plan's.
    #[must_use]
    pub const fn refusal(&self, id: LimitId, value: u64) -> Option<Status> {
        if value > self.number(id) {
            id.at_limit()
        } else {
            None
        }
    }
}

/// The limit a number of the plan's table reads as (a default that follows the path has its cap).
#[must_use]
pub const fn default_number(id: LimitId) -> u64 {
    match id.default_value() {
        LimitValue::Count(n) | LimitValue::Bytes(n) => n,
        LimitValue::PathBound { max_bytes } => max_bytes,
        LimitValue::OnePerSpaceKind => 1,
    }
}

#[cfg(test)]
#[path = "tests/limits_tests.rs"]
mod tests;
