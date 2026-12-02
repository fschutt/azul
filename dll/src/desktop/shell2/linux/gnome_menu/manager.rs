//! GNOME menu manager V2 using `dlopen`-loaded `libdbus-1.so` and `protocol_impl.rs`.

use std::{
    cell::Cell,
    collections::HashMap,
    sync::{Arc, Mutex},
};

use super::{
    register_actions_interface, register_menus_interface, DbusAction, DbusMenuGroup,
    GnomeMenuError, MenuConversion, MenuTrace,
};
use crate::desktop::shell2::linux::dbus::DBusLib;

/// GNOME menu manager loading `libdbus-1.so` at runtime for cross-compilation support.
pub struct GnomeMenuManager {
    app_name: String,
    bus_name: String,
    object_path: String,

    // Shared DBus library instance (can be shared across windows)
    dbus_lib: Arc<DBusLib>,

    // Raw DBus connection (NOT wrapped in Arc to keep it simple)
    connection: *mut crate::desktop::shell2::linux::dbus::DBusConnection,

    // Menu and action state (shared with protocol handlers)
    menu_groups: Arc<Mutex<HashMap<u32, DbusMenuGroup>>>,
    actions: Arc<Mutex<HashMap<String, DbusAction>>>,

    // What the menu last pushed via `sync_menu` showed
    // (`Menu::get_structure_hash`): an equal menu only re-registers its
    // actions, whose callbacks carry the app's new data.
    last_menu_hash: Cell<Option<u64>>,

    // Whether the steps are logged (`AZ_GNOME_MENU_DEBUG=1`, decided at the app's start)
    trace: MenuTrace,
}

/// Extract the error message string from a DBusError, falling back to "Unknown error".
///
/// # Safety
///
/// The caller must ensure `error.message` is either null or points to a valid C string.
unsafe fn dbus_error_message(error: &crate::desktop::shell2::linux::dbus::DBusError) -> String {
    if !error.message.is_null() {
        std::ffi::CStr::from_ptr(error.message)
            .to_string_lossy()
            .into_owned()
    } else {
        "Unknown error".to_string()
    }
}

impl GnomeMenuManager {
    /// Connects to the session D-Bus and exports the `org.gtk.Menus` / `org.gtk.Actions` interfaces.
    pub fn new(
        app_name: &str,
        dbus_lib: Arc<DBusLib>,
        trace: MenuTrace,
    ) -> Result<Self, GnomeMenuError> {
        trace.log(&format!(
            "Creating GNOME menu manager V2 for app: {}",
            app_name
        ));

        // Sanitize app name for DBus
        let sanitized_name = app_name
            .replace('.', "_")
            .replace(' ', "_")
            .replace('-', "_");

        let bus_name = format!("org.gtk.{}", sanitized_name);
        let object_path = format!("/org/gtk/{}", sanitized_name.replace('_', "/"));

        trace.log(&format!("Bus name: {}", bus_name));
        trace.log(&format!("Object path: {}", object_path));

        // Initialize error structure
        let mut error = crate::desktop::shell2::linux::dbus::DBusError {
            name: std::ptr::null(),
            message: std::ptr::null(),
            dummy1: 0,
            dummy2: 0,
            dummy3: 0,
            dummy4: 0,
            dummy5: 0,
            padding1: std::ptr::null_mut(),
        };

        unsafe {
            (dbus_lib.dbus_error_init)(&mut error);
        }

        // Get session bus connection
        let connection = unsafe {
            (dbus_lib.dbus_bus_get)(
                crate::desktop::shell2::linux::dbus::DBUS_BUS_SESSION,
                &mut error,
            )
        };

        if connection.is_null() {
            let error_msg = unsafe { dbus_error_message(&error) };
            unsafe {
                (dbus_lib.dbus_error_free)(&mut error);
            }
            return Err(GnomeMenuError::DbusConnectionFailed(format!(
                "Failed to connect to session bus: {}",
                error_msg
            )));
        }

        // Request the service name
        let bus_name_cstr = std::ffi::CString::new(bus_name.clone())
            .map_err(|e| GnomeMenuError::ServiceRegistrationFailed(e.to_string()))?;

        let result = unsafe {
            (dbus_lib.dbus_bus_request_name)(
                connection,
                bus_name_cstr.as_ptr(),
                crate::desktop::shell2::linux::dbus::DBUS_NAME_FLAG_DO_NOT_QUEUE,
                &mut error,
            )
        };

        const DBUS_REQUEST_NAME_REPLY_PRIMARY_OWNER: i32 = 1;

        if result != DBUS_REQUEST_NAME_REPLY_PRIMARY_OWNER {
            let error_msg = unsafe { dbus_error_message(&error) };
            unsafe {
                (dbus_lib.dbus_error_free)(&mut error);
                (dbus_lib.dbus_connection_unref)(connection);
            }
            return Err(GnomeMenuError::ServiceRegistrationFailed(format!(
                "Failed to register service name (result={}): {}",
                result, error_msg
            )));
        }

        unsafe {
            (dbus_lib.dbus_error_free)(&mut error);
        }

        trace.log("DBus service registered successfully");

        // Create shared state for protocol handlers
        let menu_groups = Arc::new(Mutex::new(HashMap::new()));
        let actions = Arc::new(Mutex::new(HashMap::new()));

        // Register org.gtk.Menus interface
        let menubar_path = format!("{}/menus/MenuBar", object_path);
        register_menus_interface(
            &dbus_lib,
            connection,
            &menubar_path,
            menu_groups.clone(),
            trace,
        )?;

        // Register org.gtk.Actions interface
        register_actions_interface(
            &dbus_lib,
            connection,
            &object_path,
            actions.clone(),
            trace,
        )?;

        trace.log("All DBus interfaces registered successfully");

        // Watch the D-Bus socket in the event loop so GNOME Shell's Start / Activate calls wake the loop.
        crate::desktop::loop_waker::watch_dbus_connection(&dbus_lib, connection);

        Ok(Self {
            app_name: app_name.to_string(),
            bus_name,
            object_path,
            dbus_lib,
            connection,
            menu_groups,
            actions,
            last_menu_hash: Cell::new(None),
            trace,
        })
    }

    /// Get the DBus service name
    pub fn get_bus_name(&self) -> &str {
        &self.bus_name
    }

    /// Get the DBus object path
    pub fn get_object_path(&self) -> &str {
        &self.object_path
    }

    /// Get the menu bar object path
    pub fn get_menubar_path(&self) -> String {
        format!("{}/menus/MenuBar", self.object_path)
    }

    /// Syncs an application `Menu` to GNOME Shell via D-Bus.
    ///
    /// When [`Menu::get_structure_hash`](azul_core::menu::Menu::get_structure_hash) is unchanged,
    /// skips rebuilding groups and only re-registers actions so per-layout menu rebuilds stay
    /// cheap while keeping callback data current.
    pub fn sync_menu(&self, menu: &azul_core::menu::Menu) -> Result<(), GnomeMenuError> {
        let hash = menu.get_structure_hash();
        let actions = MenuConversion::extract_actions(menu, self.trace)?;
        if self.last_menu_hash.get() == Some(hash) {
            self.register_actions(actions)?;
            return Ok(());
        }

        let groups = MenuConversion::convert_menu(menu, self.trace)?;

        self.update_menu(groups)?;
        self.register_actions(actions)?;

        self.last_menu_hash.set(Some(hash));
        self.trace.log("GNOME menu synced from application menu bar");
        Ok(())
    }

    /// Stores menu groups for GNOME Shell `Start()` queries.
    pub fn update_menu(&self, groups: Vec<DbusMenuGroup>) -> Result<(), GnomeMenuError> {
        let mut menu_groups = self.menu_groups.lock().unwrap();

        menu_groups.clear();
        for group in groups {
            self.trace.log(&format!(
                "Updating menu group {} with {} items",
                group.group_id,
                group.items.len()
            ));
            menu_groups.insert(group.group_id, group);
        }

        self.trace.log("Menu structure updated");
        Ok(())
    }

    /// Stores actions for GNOME Shell `Activate()` invocations.
    pub fn register_actions(&self, actions: Vec<DbusAction>) -> Result<(), GnomeMenuError> {
        let mut action_map = self.actions.lock().unwrap();

        action_map.clear();
        for action in actions {
            self.trace.log(&format!(
                "Registering action: {} (enabled: {})",
                action.name, action.enabled
            ));
            action_map.insert(action.name.clone(), action);
        }

        self.trace.log(&format!("Registered {} actions", action_map.len()));
        Ok(())
    }

    /// Sets X11 window properties advertising this menu's D-Bus service to GNOME Shell.
    pub fn set_window_properties(
        &self,
        window_id: u64,
        display: *mut std::ffi::c_void,
    ) -> Result<(), GnomeMenuError> {
        self.trace.log("Setting X11 window properties for GNOME menu");

        super::X11Properties::set_properties(
            window_id,
            display,
            &self.app_name,
            &self.bus_name,
            &self.object_path,
            self.trace,
        )?;

        self.trace.log("X11 window properties set successfully");
        Ok(())
    }

    /// Wayland equivalent of `set_window_properties` (no-op: GNOME Shell matches `xdg_toplevel` `app_id`).
    pub fn set_window_properties_wayland(
        &self,
        _surface_id: u64,
        app_id: &Option<String>,
    ) -> Result<(), GnomeMenuError> {
        self.trace.log("Wayland menu integration (using app_id matching)");

        if let Some(id) = app_id {
            self.trace.log(&format!(
                "App ID: {}, DBus name: {}, path: {}",
                id, self.bus_name, self.object_path
            ));
        } else {
            self.trace.log(&format!(
                "No app_id set. GNOME Shell may not find menus. DBus: {}",
                self.bus_name
            ));
        }

        // Note: GNOME Shell on Wayland automatically discovers DBus menu services
        // by matching the app_id from xdg_toplevel with the DBus bus name.
        // No explicit property setting required.
        Ok(())
    }

    /// Drains and dispatches pending incoming D-Bus messages.
    pub fn process_messages(&self) {
        unsafe {
            // Non-blocking: read once, dispatch until the queue is empty
            // (`read_write_dispatch` handled one message per call).
            crate::desktop::shell2::linux::dbus::drain_connection(&self.dbus_lib, self.connection);
        }
    }
}

impl Drop for GnomeMenuManager {
    fn drop(&mut self) {
        self.trace.log(&format!(
            "Cleaning up GNOME menu manager V2 for: {}",
            self.app_name
        ));

        if !self.connection.is_null() {
            unsafe {
                (self.dbus_lib.dbus_connection_flush)(self.connection);
                (self.dbus_lib.dbus_connection_unref)(self.connection);
            }
        }
    }
}
