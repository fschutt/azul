//! A name for our window that another program can use (`xdg-foreign`). The desktop portal gets it with each request for a dialog, so
//! that the compositor keeps the dialog in front of the window that asked.
//!
//! The compositor gives the name out once the window has its role: `export` is sent, and the event `handle` brings the name.

use std::{
    ffi::{c_char, c_void, CStr},
    sync::OnceLock,
};

use super::{
    defines::{wl_interface, wl_message, wl_proxy, wl_registry, wl_surface, SyncInterface},
    WaylandWindow,
};

/// The versions of the protocol. Older desktops have only the first one. The messages are the same in both, the names differ.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Version {
    One,
    Two,
}

/// What a window keeps of the protocol.
#[derive(Default)]
pub(super) struct Foreign {
    exporter: Option<(Version, *mut wl_proxy)>,
    exported: Option<*mut wl_proxy>,
    /// The name, valid while `exported` exists.
    handle: Option<String>,
}

/// An interface whose messages carry no object of a known type.
fn interface(
    name: &'static CStr,
    requests: &[(&'static CStr, &'static CStr)],
    events: &[(&'static CStr, &'static CStr)],
) -> SyncInterface {
    let no_types: &'static [*const wl_interface; 2] = Box::leak(Box::new([std::ptr::null(); 2]));
    let messages = |list: &[(&'static CStr, &'static CStr)]| -> &'static [wl_message] {
        let list = list.iter().map(|(name, signature)| wl_message {
            name: name.as_ptr(),
            signature: signature.as_ptr(),
            types: no_types.as_ptr(),
        });
        Box::leak(list.collect::<Vec<_>>().into_boxed_slice())
    };
    let (requests, events) = (messages(requests), messages(events));
    let count = |list: &[wl_message]| i32::try_from(list.len()).unwrap_or_default();
    SyncInterface(Box::leak(Box::new(wl_interface {
        name: name.as_ptr(),
        version: 1,
        method_count: count(requests),
        methods: requests.as_ptr(),
        event_count: count(events),
        events: events.as_ptr(),
    })))
}

fn exporter_interface(version: Version) -> &'static wl_interface {
    static ONE: OnceLock<SyncInterface> = OnceLock::new();
    static TWO: OnceLock<SyncInterface> = OnceLock::new();
    let interface = match version {
        Version::One => ONE.get_or_init(|| interface(c"zxdg_exporter_v1", &[(c"destroy", c""), (c"export", c"no")], &[])),
        Version::Two => {
            TWO.get_or_init(|| interface(c"zxdg_exporter_v2", &[(c"destroy", c""), (c"export_toplevel", c"no")], &[]))
        }
    };
    interface.0
}

fn exported_interface(version: Version) -> &'static wl_interface {
    static ONE: OnceLock<SyncInterface> = OnceLock::new();
    static TWO: OnceLock<SyncInterface> = OnceLock::new();
    let interface = match version {
        Version::One => ONE.get_or_init(|| interface(c"zxdg_exported_v1", &[(c"destroy", c"")], &[(c"handle", c"s")])),
        Version::Two => TWO.get_or_init(|| interface(c"zxdg_exported_v2", &[(c"destroy", c"")], &[(c"handle", c"s")])),
    };
    interface.0
}

#[repr(C)]
struct ExportedListener {
    handle: extern "C" fn(*mut c_void, *mut wl_proxy, *const c_char),
}

static EXPORTED_LISTENER: ExportedListener = ExportedListener { handle: take_handle };

extern "C" fn take_handle(data: *mut c_void, _exported: *mut wl_proxy, handle: *const c_char) {
    if handle.is_null() {
        return;
    }
    // SAFETY: the data pointer is the window that exported itself, and the text ends with a zero.
    let (window, handle) = unsafe { (&mut *data.cast::<WaylandWindow>(), CStr::from_ptr(handle)) };
    window.foreign.handle = Some(handle.to_string_lossy().into_owned());
    window.note_front_window();
}

impl WaylandWindow {
    /// Takes the exporter that the compositor announced. The second version wins if there are both.
    pub(super) fn bind_exporter(&mut self, registry: *mut wl_registry, name: u32, version: Version) {
        if self.foreign.exporter.is_some_and(|(bound, _)| bound >= version) {
            return;
        }
        // SAFETY: the registry has just announced this name for this interface.
        let exporter =
            unsafe { (self.wayland.wl_registry_bind)(registry, name, exporter_interface(version), 1) }.cast::<wl_proxy>();
        if exporter.is_null() {
            return;
        }
        if let Some((_, older)) = self.foreign.exporter.replace((version, exporter)) {
            // SAFETY: bound above in an earlier call, and used by no one else.
            unsafe { (self.wayland.wl_proxy_destroy)(older) };
        }
    }

    /// Asks for the name of this window. The surface needs its role as a window first.
    pub(super) fn export_toplevel(&mut self) {
        /// Request 1 of the exporter, with a new object and the surface.
        type Export =
            unsafe extern "C" fn(*mut wl_proxy, u32, *const wl_interface, *mut c_void, *mut wl_surface) -> *mut wl_proxy;
        const EXPORT: u32 = 1;
        let Some((version, exporter)) = self.foreign.exporter else {
            return;
        };
        // SAFETY: the types are those of the request `export`. The listener is a static, and `rebind_listeners` keeps its data pointer
        // on this window.
        unsafe {
            let export: Export = std::mem::transmute(self.wayland.wl_proxy_marshal_constructor);
            let exported = export(
                exporter,
                EXPORT,
                exported_interface(version),
                std::ptr::null_mut(),
                self.surface,
            );
            if exported.is_null() {
                return;
            }
            let window = std::ptr::from_mut(self).cast();
            (self.wayland.wl_proxy_add_listener)(exported, std::ptr::from_ref(&EXPORTED_LISTENER).cast(), window);
            self.track_listener(exported);
            self.foreign.exported = Some(exported);
        }
    }

    /// A dialog that is asked for from now on belongs to this window, if it has the keyboard and a name.
    pub(super) fn note_front_window(&self) {
        if !self.common.current_window_state().window_focused {
            return;
        }
        let name = self
            .foreign
            .handle
            .as_ref()
            .map(|handle| format!("wayland:{handle}"))
            .unwrap_or_default();
        super::super::registry::note_front_window(self.surface as u64, name);
    }

    /// Takes the name back, before the surface goes.
    pub(super) fn end_export(&mut self) {
        let exporter = self.foreign.exporter.take().map(|(_, exporter)| exporter);
        self.foreign.handle = None;
        for proxy in self.foreign.exported.take().into_iter().chain(exporter) {
            // SAFETY: both are proxies of this window, and each is taken out of its field before.
            unsafe { (self.wayland.wl_proxy_destroy)(proxy) };
        }
    }
}
