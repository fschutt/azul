//! Windows file drag-and-drop via OLE `IDropTarget`.
//!
//! Delivers `DragEnter`/`DragOver` (hover), `DragLeave` (cancel), and `Drop` into
//! `FileDropManager` and `route_main_window_result` (unlike `DragAcceptFiles`/`WM_DROPFILES`):
//! - `register_drag_drop(hwnd)`: initializes STA OLE and registers `IDropTarget` after window registration.
//! - `revoke_drag_drop(hwnd)`: revokes registration on `WM_DESTROY` while the `HWND` is valid.
//! Uses metadata-only `windows` bindings so cross-compilation works from non-Windows hosts.

use std::sync::Once;

use windows::{
    core::{implement, Ref},
    Win32::{
        Foundation::{HWND, POINTL},
        System::{
            Com::{IDataObject, DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL},
            Ole::{
                IDropTarget, IDropTarget_Impl, OleInitialize, RegisterDragDrop, ReleaseStgMedium,
                RevokeDragDrop, CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE,
            },
            SystemServices::MODIFIERKEYS_FLAGS,
        },
        UI::Shell::{DragQueryFileW, HDROP},
    },
};

use super::{dlopen, registry, Win32Window};

/// Ensures the calling thread is OLE-initialized as an STA once (`RegisterDragDrop` fails with
/// `E_OUTOFMEMORY` on uninitialized or MTA threads, and toast `CoRegisterClassObject` also needs STA).
pub(crate) fn ensure_ole_initialized() {
    static OLE_INIT: Once = Once::new();
    OLE_INIT.call_once(|| unsafe {
        // `None` reserved arg. Ignore HRESULT: `S_FALSE` means already initialized on this thread.
        let _ = OleInitialize(None);
    });
}

/// Register `hwnd` as an OLE drop target. Idempotent-safe to call once per
/// window at creation. The COM object owns its own lifetime via the ref that
/// `RegisterDragDrop` takes (`AddRef`); we drop our local handle afterwards.
pub fn register_drag_drop(hwnd: dlopen::HWND) {
    ensure_ole_initialized();
    let target: IDropTarget = FileDropTarget { hwnd }.into();
    unsafe {
        if let Err(e) = RegisterDragDrop(HWND(hwnd), &target) {
            crate::log_warn!(
                crate::desktop::shell2::common::debug_server::LogCategory::Window,
                "[Win32] RegisterDragDrop failed: {e:?}"
            );
        }
    }
    // `target` is dropped here; the COM ref held by RegisterDragDrop keeps the
    // object alive until `RevokeDragDrop`.
}

/// Revoke the OLE drop target for `hwnd`. Must run while the HWND is still
/// alive (call from `WM_DESTROY`).
pub fn revoke_drag_drop(hwnd: dlopen::HWND) {
    unsafe {
        let _ = RevokeDragDrop(HWND(hwnd));
    }
}

/// Extract the dropped file paths from a data object (CF_HDROP / HGLOBAL).
/// Returns an empty vec if the data object does not carry files.
fn extract_paths(data: &IDataObject) -> Vec<String> {
    let format = FORMATETC {
        cfFormat: CF_HDROP.0,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    };

    let mut medium = match unsafe { data.GetData(&format) } {
        Ok(m) => m,
        Err(_) => return Vec::new(),
    };

    // For CF_HDROP the medium is an HGLOBAL whose handle is itself the HDROP.
    let hglobal = unsafe { medium.u.hGlobal };
    let hdrop = HDROP(hglobal.0);

    let mut paths = Vec::new();
    if !hdrop.0.is_null() {
        // 0xFFFF_FFFF -> return the file count.
        let count = unsafe { DragQueryFileW(hdrop, 0xFFFF_FFFF, None) };
        for i in 0..count {
            let len = unsafe { DragQueryFileW(hdrop, i, None) };
            if len == 0 {
                continue;
            }
            // +1 for the NUL terminator the API writes.
            let mut buffer = vec![0u16; (len + 1) as usize];
            let written = unsafe { DragQueryFileW(hdrop, i, Some(&mut buffer)) };
            paths.push(String::from_utf16_lossy(&buffer[..written as usize]));
        }
    }

    unsafe {
        ReleaseStgMedium(&mut medium);
    }

    paths
}

/// Resolve the `Win32Window` for `hwnd` from the global registry and run `f`,
/// routing the resulting `ProcessEventResult` through the window's normal
/// repaint path.
fn with_window<F>(hwnd: dlopen::HWND, f: F)
where
    F: FnOnce(&mut Win32Window) -> azul_core::events::ProcessEventResult,
{
    if let Some(window_ptr) = registry::get_window(hwnd) {
        // SAFETY: the registry holds the live `Box::into_raw` pointer for the
        // window; the WndProc callbacks deref it the same way.
        let window: &mut Win32Window = unsafe { &mut *window_ptr };
        let result = f(window);
        window.route_main_window_result(hwnd, result);
    }
}

/// The OLE drop target COM object. Holds the raw HWND and resolves the owning
/// `Win32Window` lazily from the registry on each callback.
#[implement(IDropTarget)]
struct FileDropTarget {
    hwnd: dlopen::HWND,
}

#[allow(non_snake_case)]
impl IDropTarget_Impl for FileDropTarget_Impl {
    fn DragEnter(
        &self,
        pdataobj: Ref<IDataObject>,
        _grfkeystate: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let paths = pdataobj.as_ref().map(extract_paths).unwrap_or_default();
        let accept = !paths.is_empty();
        if accept {
            // Forward drag coordinates (screen px) since OS drags do not emit cursor move events.
            with_window(self.hwnd, |w| {
                w.handle_file_drag_entered(paths, (pt.x, pt.y))
            });
        }
        if !pdweffect.is_null() {
            unsafe {
                *pdweffect = if accept {
                    DROPEFFECT_COPY
                } else {
                    DROPEFFECT_NONE
                };
            }
        }
        Ok(())
    }

    fn DragOver(
        &self,
        _grfkeystate: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        // Refresh drag position and hit test so `HoveredFile` tracks the node under the cursor.
        with_window(self.hwnd, |w| w.handle_file_drag_moved((pt.x, pt.y)));
        if !pdweffect.is_null() {
            unsafe {
                *pdweffect = DROPEFFECT_COPY;
            }
        }
        Ok(())
    }

    fn DragLeave(&self) -> windows::core::Result<()> {
        with_window(self.hwnd, |w| w.handle_file_drag_exited());
        Ok(())
    }

    fn Drop(
        &self,
        pdataobj: Ref<IDataObject>,
        _grfkeystate: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let paths = pdataobj.as_ref().map(extract_paths).unwrap_or_default();
        let accept = !paths.is_empty();
        if accept {
            with_window(self.hwnd, |w| w.handle_file_drop(paths, (pt.x, pt.y)));
        }
        if !pdweffect.is_null() {
            unsafe {
                *pdweffect = if accept {
                    DROPEFFECT_COPY
                } else {
                    DROPEFFECT_NONE
                };
            }
        }
        Ok(())
    }
}
