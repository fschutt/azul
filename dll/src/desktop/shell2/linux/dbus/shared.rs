//! The one loaded libdbus of the process.

use std::sync::{Arc, OnceLock};

use super::DBusLib;
use crate::{desktop::shell2::common::debug_server::LogCategory, log_debug};

/// The library, loaded by the first caller; `None` when this computer has none.
static DBUS_LIB: OnceLock<Option<Arc<DBusLib>>> = OnceLock::new();

/// The libdbus-1.so of this process. The first call loads it, all later ones get the same; `None` on a computer without it: the
/// program runs then, without a tray icon and without notifications.
pub fn get_shared_dbus_lib() -> Option<Arc<DBusLib>> {
    DBUS_LIB
        .get_or_init(|| match DBusLib::new() {
            Ok(lib) => Some(lib),
            Err(why) => {
                log_debug!(LogCategory::Platform, "[dbus] libdbus-1.so does not load: {}", why);
                None
            }
        })
        .clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg_attr(miri, ignore = "Miri does not support dlopen")]
    fn every_caller_gets_the_same_library() {
        match (get_shared_dbus_lib(), get_shared_dbus_lib()) {
            (Some(first), Some(second)) => assert!(Arc::ptr_eq(&first, &second)),
            (None, None) => {}
            (first, second) => panic!("one call has the library, the other has not: {} {}", first.is_some(), second.is_some()),
        }
    }
}
