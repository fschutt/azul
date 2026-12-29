//! Debug/inspector server and E2E runner integration.
//!
//! With `debug-server` or `e2e-scripting` enabled, re-exports the dispatcher, schema, and runner
//! from [`azul_layout::e2e`] alongside [`platform`] host hooks (HTTP debugger UI server under
//! `debug-server` and the script pump/screenshot hooks). Without those features, [`stub`] keeps
//! `AZ_DEBUG` a no-op with no server socket or E2E machinery linked.
//!
//! The `log_*!` macros remain compiled at all call sites using `if is_debug_enabled()` so format
//! arguments always type-check while optimizing away in lean builds (`is_debug_enabled()` is
//! `const false`).

// Expose the E2E engine (`azul_layout::e2e`) whenever either `debug-server` or `e2e-scripting`
// is enabled so `AZ_E2E=...` works without pulling in the HTTP server.
#[cfg(any(feature = "debug-server", feature = "e2e-scripting"))]
pub use azul_layout::e2e::*;

// `platform` provides both the HTTP server (gated internally on `debug-server`) and the
// `e2e-scripting` host hooks (request pump timer and native screenshot support).
#[cfg(any(feature = "debug-server", feature = "e2e-scripting"))]
mod platform;
#[cfg(any(feature = "debug-server", feature = "e2e-scripting"))]
pub use platform::*;

// Who may talk to the HTTP server: the host, the origin and the key of a request.
#[cfg(any(feature = "debug-server", feature = "e2e-scripting"))]
pub mod guard;

// Whose program asks: the account behind a connection.
#[cfg(any(feature = "debug-server", feature = "e2e-scripting"))]
pub mod caller;

// The no-server, no-engine build keeps the stubs.
#[cfg(not(any(feature = "debug-server", feature = "e2e-scripting")))]
mod stub;
#[cfg(not(any(feature = "debug-server", feature = "e2e-scripting")))]
pub use stub::*;

/// Returns `true` when per-node `LayoutDebugMessage` tracing is active (`is_debug_enabled()` and
/// `AZ_LAYOUT_TRACE=1`, opted in explicitly to avoid per-node formatting overhead during E2E runs).
pub fn layout_trace_enabled(shell: &crate::desktop::shell_settings::ShellSettings) -> bool {
    is_debug_enabled() && shell.layout_trace
}

// Logging macros.

// Always-on platform logging (`plog_*!`): routes to the standard `log` facade when the
// `logging` feature is enabled (independent of the debug server so lean builds can still emit
// logs when a `log` logger is installed) and compiles to a type-checked no-op otherwise.
// Messages take no `LogCategory`/window argument and should include a `[subsystem]` prefix.

/// Always-on platform trace log (routes to the `log` crate facade).
#[macro_export]
macro_rules! plog_trace {
    ($($arg:tt)*) => {{
        #[cfg(feature = "logging")]
        { log::trace!($($arg)*); }
        #[cfg(not(feature = "logging"))]
        { let _ = format_args!($($arg)*); }
    }};
}

/// Always-on platform debug log (routes to the `log` crate facade).
#[macro_export]
macro_rules! plog_debug {
    ($($arg:tt)*) => {{
        #[cfg(feature = "logging")]
        { log::debug!($($arg)*); }
        #[cfg(not(feature = "logging"))]
        { let _ = format_args!($($arg)*); }
    }};
}

/// Always-on platform info log (routes to the `log` crate facade).
#[macro_export]
macro_rules! plog_info {
    ($($arg:tt)*) => {{
        #[cfg(feature = "logging")]
        { log::info!($($arg)*); }
        #[cfg(not(feature = "logging"))]
        { let _ = format_args!($($arg)*); }
    }};
}

/// Always-on platform warning log (routes to the `log` crate facade).
#[macro_export]
macro_rules! plog_warn {
    ($($arg:tt)*) => {{
        #[cfg(feature = "logging")]
        { log::warn!($($arg)*); }
        #[cfg(not(feature = "logging"))]
        { let _ = format_args!($($arg)*); }
    }};
}

/// Always-on platform error log (routes to the `log` crate facade).
#[macro_export]
macro_rules! plog_error {
    ($($arg:tt)*) => {{
        #[cfg(feature = "logging")]
        { log::error!($($arg)*); }
        #[cfg(not(feature = "logging"))]
        { let _ = format_args!($($arg)*); }
    }};
}

/// Logs a trace message if runtime `log_gate::should_log` passes (skips formatting otherwise).
#[macro_export]
macro_rules! log_trace {
    ($cat:expr, $($arg:tt)*) => {
        if $crate::desktop::shell2::common::log_gate::should_log(
            $cat,
            $crate::desktop::shell2::common::log_gate::Level::Trace,
        ) {
            $crate::desktop::shell2::common::log_gate::emit_at(
                $crate::desktop::shell2::common::debug_server::LogLevel::Trace,
                $cat,
                format!($($arg)*),
                None,
            );
        }
    };
    ($cat:expr, $win:expr, $($arg:tt)*) => {
        if $crate::desktop::shell2::common::log_gate::should_log(
            $cat,
            $crate::desktop::shell2::common::log_gate::Level::Trace,
        ) {
            $crate::desktop::shell2::common::log_gate::emit_at(
                $crate::desktop::shell2::common::debug_server::LogLevel::Trace,
                $cat,
                format!($($arg)*),
                Some($win),
            );
        }
    };
}

/// Logs a debug message if runtime `log_gate::should_log` passes (skips formatting otherwise).
#[macro_export]
macro_rules! log_debug {
    ($cat:expr, $($arg:tt)*) => {
        if $crate::desktop::shell2::common::log_gate::should_log(
            $cat,
            $crate::desktop::shell2::common::log_gate::Level::Debug,
        ) {
            $crate::desktop::shell2::common::log_gate::emit_at(
                $crate::desktop::shell2::common::debug_server::LogLevel::Debug,
                $cat,
                format!($($arg)*),
                None,
            );
        }
    };
    ($cat:expr, $win:expr, $($arg:tt)*) => {
        if $crate::desktop::shell2::common::log_gate::should_log(
            $cat,
            $crate::desktop::shell2::common::log_gate::Level::Debug,
        ) {
            $crate::desktop::shell2::common::log_gate::emit_at(
                $crate::desktop::shell2::common::debug_server::LogLevel::Debug,
                $cat,
                format!($($arg)*),
                Some($win),
            );
        }
    };
}

/// Logs an info message if runtime `log_gate::should_log` passes (skips formatting otherwise).
#[macro_export]
macro_rules! log_info {
    ($cat:expr, $($arg:tt)*) => {
        if $crate::desktop::shell2::common::log_gate::should_log(
            $cat,
            $crate::desktop::shell2::common::log_gate::Level::Info,
        ) {
            $crate::desktop::shell2::common::log_gate::emit_at(
                $crate::desktop::shell2::common::debug_server::LogLevel::Info,
                $cat,
                format!($($arg)*),
                None,
            );
        }
    };
    ($cat:expr, $win:expr, $($arg:tt)*) => {
        if $crate::desktop::shell2::common::log_gate::should_log(
            $cat,
            $crate::desktop::shell2::common::log_gate::Level::Info,
        ) {
            $crate::desktop::shell2::common::log_gate::emit_at(
                $crate::desktop::shell2::common::debug_server::LogLevel::Info,
                $cat,
                format!($($arg)*),
                Some($win),
            );
        }
    };
}

/// Logs a warning message if runtime `log_gate::should_log` passes (skips formatting otherwise).
#[macro_export]
macro_rules! log_warn {
    ($cat:expr, $($arg:tt)*) => {
        if $crate::desktop::shell2::common::log_gate::should_log(
            $cat,
            $crate::desktop::shell2::common::log_gate::Level::Warn,
        ) {
            $crate::desktop::shell2::common::log_gate::emit_at(
                $crate::desktop::shell2::common::debug_server::LogLevel::Warn,
                $cat,
                format!($($arg)*),
                None,
            );
        }
    };
    ($cat:expr, $win:expr, $($arg:tt)*) => {
        if $crate::desktop::shell2::common::log_gate::should_log(
            $cat,
            $crate::desktop::shell2::common::log_gate::Level::Warn,
        ) {
            $crate::desktop::shell2::common::log_gate::emit_at(
                $crate::desktop::shell2::common::debug_server::LogLevel::Warn,
                $cat,
                format!($($arg)*),
                Some($win),
            );
        }
    };
}

/// Logs an error message if runtime `log_gate::should_log` passes (skips formatting otherwise).
#[macro_export]
macro_rules! log_error {
    ($cat:expr, $($arg:tt)*) => {
        if $crate::desktop::shell2::common::log_gate::should_log(
            $cat,
            $crate::desktop::shell2::common::log_gate::Level::Error,
        ) {
            $crate::desktop::shell2::common::log_gate::emit_at(
                $crate::desktop::shell2::common::debug_server::LogLevel::Error,
                $cat,
                format!($($arg)*),
                None,
            );
        }
    };
    ($cat:expr, $win:expr, $($arg:tt)*) => {
        if $crate::desktop::shell2::common::log_gate::should_log(
            $cat,
            $crate::desktop::shell2::common::log_gate::Level::Error,
        ) {
            $crate::desktop::shell2::common::log_gate::emit_at(
                $crate::desktop::shell2::common::debug_server::LogLevel::Error,
                $cat,
                format!($($arg)*),
                Some($win),
            );
        }
    };
}
