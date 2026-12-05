//! Process-wide singleton `DBusLib` instance loaded once at startup.

use std::sync::{Arc, OnceLock};

use super::MenuTrace;
use crate::desktop::shell2::linux::dbus::DBusLib;

/// Global shared DBus library instance, initialized once
static DBUS_LIB: OnceLock<Option<Arc<DBusLib>>> = OnceLock::new();

/// Returns the process-wide `DBusLib` singleton, loading `libdbus-1.so` on first call (or `None` if unavailable).
pub fn get_shared_dbus_lib() -> Option<Arc<DBusLib>> {
    get_shared_dbus_lib_traced(MenuTrace::OFF)
}

/// Like [`get_shared_dbus_lib`], logging the load attempt and outcome via `trace` on initialization.
pub fn get_shared_dbus_lib_traced(trace: MenuTrace) -> Option<Arc<DBusLib>> {
    DBUS_LIB
        .get_or_init(|| {
            trace.log("Attempting to load libdbus-1.so");

            match DBusLib::new() {
                Ok(lib) => {
                    trace.log("Successfully loaded libdbus-1.so");
                    Some(lib)
                }
                Err(e) => {
                    trace.log(&format!("Failed to load libdbus-1.so: {}", e));
                    None
                }
            }
        })
        .clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(target_os = "linux")]
    #[cfg_attr(miri, ignore = "Miri does not support dlopen")]
    fn test_dbus_library_loading() {
        // This test requires libdbus-1.so to be installed
        match get_shared_dbus_lib() {
            Some(_lib) => {
                println!("DBus library loaded successfully");
            }
            None => {
                println!("DBus library not available (expected if not installed)");
            }
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "Miri does not support dlopen")]
    fn test_shared_instance() {
        let lib1 = get_shared_dbus_lib();
        let lib2 = get_shared_dbus_lib();

        match (lib1, lib2) {
            (Some(l1), Some(l2)) => {
                assert!(Arc::ptr_eq(&l1, &l2));
            }
            (None, None) => {
                // Both None is also fine (library not available)
            }
            _ => panic!("Inconsistent library state"),
        }
    }
}
