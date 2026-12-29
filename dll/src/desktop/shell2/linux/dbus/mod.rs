//! libdbus-1.so, loaded when the program first talks to the session bus: a program that is linked
//! against it would not start on a computer without it.

pub mod dlopen;
mod shared;

pub use shared::get_shared_dbus_lib;
pub use dlopen::{
    DBusConnection, DBusError, DBusLib, DBusMessage, DBusMessageIter, DBusObjectPathVTable,
    DBusPendingCall, DBUS_MESSAGE_TYPE_ERROR, DBUS_TIMEOUT_USE_DEFAULT,
    DBUS_BUS_SESSION, DBUS_DISPATCH_COMPLETE, DBUS_DISPATCH_DATA_REMAINS,
    DBUS_DISPATCH_NEED_MEMORY, DBUS_HANDLER_RESULT_HANDLED, DBUS_HANDLER_RESULT_NEED_MEMORY,
    DBUS_HANDLER_RESULT_NOT_YET_HANDLED, DBUS_NAME_FLAG_DO_NOT_QUEUE, DBUS_TYPE_ARRAY,
    DBUS_TYPE_BOOLEAN, DBUS_TYPE_BYTE, DBUS_TYPE_DICT_ENTRY, DBUS_TYPE_INT32,
    DBUS_TYPE_OBJECT_PATH, DBUS_TYPE_STRING, DBUS_TYPE_STRUCT, DBUS_TYPE_UINT32, DBUS_TYPE_VARIANT,
};

/// How many messages one [`drain_connection`] dispatches before it yields to
/// the rest of the loop iteration. A panel that floods the connection must
/// not starve the windows; what is left is announced through the loop waker,
/// so the next iteration continues without parking.
pub const MAX_DISPATCH_PER_DRAIN: usize = 256;

/// Reads pending socket bytes, flushes queued writes, and dispatches parsed messages without blocking.
///
/// Unlike `dbus_connection_read_write_dispatch` (which either reads or dispatches one message per call,
/// leaving newly read messages invisible to `poll(2)`), this reads once and drains until
/// [`DBUS_DISPATCH_COMPLETE`]. Returns `false` if the connection is closed.
///
/// # Safety
/// `conn` must be a live connection obtained from `lib`, used on the event-loop thread.
pub unsafe fn drain_connection(lib: &DBusLib, conn: *mut DBusConnection) -> bool {
    if conn.is_null() {
        return false;
    }
    // Non-blocking (timeout 0): reads at most what the socket holds right
    // now and flushes the outgoing queue as far as the socket takes it.
    let connected = unsafe { (lib.dbus_connection_read_write)(conn, 0) } != 0;
    for _ in 0..MAX_DISPATCH_PER_DRAIN {
        if unsafe { (lib.dbus_connection_dispatch)(conn) } != DBUS_DISPATCH_DATA_REMAINS {
            return connected;
        }
    }
    // Budget spent with messages left: come back without parking.
    crate::desktop::loop_waker::wake();
    connected
}

/// Returns `true` if parsed messages remain in `conn`'s incoming queue (e.g., queued during
/// `send_with_reply_and_block`, so `poll(2)` on the socket will not wake for them).
///
/// # Safety
/// As [`drain_connection`].
pub unsafe fn has_undispatched_messages(lib: &DBusLib, conn: *mut DBusConnection) -> bool {
    !conn.is_null()
        && unsafe { (lib.dbus_connection_get_dispatch_status)(conn) } == DBUS_DISPATCH_DATA_REMAINS
}

/// The connection's socket, for a poll set. `None` before authentication has
/// finished or on a non-socket transport.
///
/// # Safety
/// As [`drain_connection`].
pub unsafe fn connection_fd(lib: &DBusLib, conn: *mut DBusConnection) -> Option<i32> {
    if conn.is_null() {
        return None;
    }
    let mut fd: core::ffi::c_int = -1;
    let ok = unsafe { (lib.dbus_connection_get_unix_fd)(conn, &mut fd) } != 0;
    (ok && fd >= 0).then_some(fd)
}
