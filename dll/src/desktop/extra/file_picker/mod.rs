//! The file pickers of every system, as `azul-layout` finds them.
//!
//! - Desktop: the dialogs of the system open inside this process and answer later ([`macos`], [`windows`], [`linux`]). These files
//!   take texts, numbers and the window that asked; what they need from the rest of azul is put together here.
//! - iOS and Android: [`FilePickerHandle`]s that `UIDocumentPickerViewController` or an `ACTION_OPEN_DOCUMENT` activity fills in.
//!
//! [`ensure_file_picker_backend`] installs them at the start of the app, before the first window.

use azul_css::{corety::OptionString, AzString, OptionStringVec};
// Re-exported from `azul_layout::desktop::dialogs` so platform submodules can import from `super`.
pub use azul_layout::desktop::dialogs::{FilePickerHandle, FilePickerStatus};

#[cfg(target_os = "android")]
pub mod android;
#[cfg(target_os = "ios")]
pub mod ios;
#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
pub mod registered;
#[cfg(target_os = "windows")]
pub mod windows;

/// Installs the pickers of this system in `azul-layout`, once.
pub fn ensure_file_picker_backend() {
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    {
        // The second call finds the dialogs in place.
        let _first = azul_layout::desktop::native_dialog::install(DIALOGS);
    }
    #[cfg(any(target_os = "ios", target_os = "android"))]
    {
        static DONE: std::sync::OnceLock<()> = std::sync::OnceLock::new();
        DONE.get_or_init(|| {
            crate::plog_info!("[file_picker] registering the async OS picker backend");
            azul_layout::desktop::dialogs::register_file_picker_backend(
                azul_layout::desktop::dialogs::FilePickerBackend {
                    open_file: apply_open_file,
                    save_file: apply_save_file,
                    open_directory: apply_open_directory,
                    open_folder: apply_open_folder,
                    export_bytes: apply_export_bytes,
                },
            );
        });
    }
}

#[cfg(target_os = "macos")]
const DIALOGS: azul_layout::desktop::native_dialog::NativeDialogs = azul_layout::desktop::native_dialog::NativeDialogs {
    pick: macos::pick,
    color: macos::color,
    message: macos::message,
    registered: registered::ask,
};

#[cfg(target_os = "windows")]
const DIALOGS: azul_layout::desktop::native_dialog::NativeDialogs = azul_layout::desktop::native_dialog::NativeDialogs {
    pick: |request| windows::pick(request, window_that_asks()),
    color: |request| windows::color(request, window_that_asks()),
    message: windows::message,
    registered: registered::ask,
};

#[cfg(target_os = "linux")]
const DIALOGS: azul_layout::desktop::native_dialog::NativeDialogs = azul_layout::desktop::native_dialog::NativeDialogs {
    pick: |request| linux::pick(request, crate::desktop::shell2::linux::registry::front_window()),
    color: |request| linux::color(request, crate::desktop::shell2::linux::registry::front_window()),
    message: linux::message,
    registered: registered::ask,
};

/// The window that a dialog belongs to: the active one of this thread, or one that is open when another app is in front. A menu of ours
/// is none, because it closes with the click that asked for the dialog; then it is the window that the menu belongs to.
#[cfg(target_os = "windows")]
fn window_that_asks() -> isize {
    use ::windows::Win32::{
        Foundation::HWND,
        UI::{
            Input::KeyboardAndMouse::GetActiveWindow,
            WindowsAndMessaging::{GetWindow, GetWindowLongW, IsWindowVisible, GWL_EXSTYLE, GW_OWNER, WS_EX_TOOLWINDOW},
        },
    };
    let is_menu = |window: HWND| {
        // SAFETY: reads a number of a window; for one that is gone the answer is 0.
        unsafe { GetWindowLongW(window, GWL_EXSTYLE) }.cast_unsigned() & WS_EX_TOOLWINDOW.0 != 0
    };
    // SAFETY: takes no argument and answers with null when this thread has no active window.
    let mut window = unsafe { GetActiveWindow() };
    while !window.is_invalid() && is_menu(window) {
        // SAFETY: the owner of a window, or an error when it has none.
        window = unsafe { GetWindow(window, GW_OWNER) }.unwrap_or_default();
    }
    if window.is_invalid() {
        let open = crate::desktop::shell2::windows::registry::get_all_window_handles().into_iter().map(HWND);
        // SAFETY: asks about a window of this thread.
        window = open.into_iter().find(|w| !is_menu(*w) && unsafe { IsWindowVisible(*w) }.as_bool()).unwrap_or_default();
    }
    window.0 as isize
}

/// Starts an async open-file request on a phone and returns a `Pending` handle.
#[allow(unused_variables)] // every cfg arm consumes the inputs
pub fn apply_open_file(
    title: AzString,
    default_path: OptionString,
    filter_descriptors: OptionStringVec,
    allow_multiple: bool,
) -> FilePickerHandle {
    let handle = FilePickerHandle::new_pending();
    #[cfg(target_os = "ios")]
    ios::dispatch_open_file(
        handle.clone(),
        title,
        default_path,
        filter_descriptors,
        allow_multiple,
    );
    #[cfg(target_os = "android")]
    android::dispatch_open_file(
        handle.clone(),
        title,
        default_path,
        filter_descriptors,
        allow_multiple,
    );
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    {
        handle.set_status(FilePickerStatus::Cancelled);
    }
    handle
}

/// Save-file request (unsupported on mobile until write-through document export lands; fails
/// immediately with an error that says so).
#[allow(unused_variables)]
pub fn apply_save_file(title: AzString, default_path: OptionString) -> FilePickerHandle {
    let handle = FilePickerHandle::new_pending();
    #[cfg(target_os = "ios")]
    fail(&handle, IOS_SAVE_UNAVAILABLE);
    #[cfg(target_os = "android")]
    fail(&handle, ANDROID_SAVE_UNAVAILABLE);
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    {
        handle.set_status(FilePickerStatus::Cancelled);
    }
    handle
}

/// Directory-picker request (dispatched on iOS via `UIDocumentPickerViewController`; fails with an
/// unavailable error on Android where SAF trees do not map to filesystem paths).
#[allow(unused_variables)]
pub fn apply_open_directory(title: AzString, default_path: OptionString) -> FilePickerHandle {
    let handle = FilePickerHandle::new_pending();
    #[cfg(target_os = "ios")]
    ios::dispatch_open_directory(handle.clone(), title, default_path);
    #[cfg(target_os = "android")]
    fail(&handle, ANDROID_FOLDER_UNAVAILABLE);
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    {
        handle.set_status(FilePickerStatus::Cancelled);
    }
    handle
}

/// Folder request (`FileDialog::open_folder`): a folder the person grants and the app can use again, answered as the locator
/// `Documents` takes. Android: the system's tree picker with a persisted grant; iOS: the document picker's security-scoped folder.
#[allow(unused_variables)]
pub fn apply_open_folder(title: AzString, default_path: OptionString) -> FilePickerHandle {
    let handle = FilePickerHandle::new_pending();
    #[cfg(target_os = "ios")]
    ios::dispatch_open_directory(handle.clone(), title, default_path);
    #[cfg(target_os = "android")]
    android::dispatch_open_folder(handle.clone(), title, default_path);
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    {
        handle.set_status(FilePickerStatus::Cancelled);
    }
    handle
}

/// Export request (`FileDialog::export_bytes`): the system's "save as"; the answer is the name the bytes were saved under, given
/// after the write. Android: `ACTION_CREATE_DOCUMENT` and a write through the document it creates; iOS: the export picker.
#[allow(unused_variables)]
pub fn apply_export_bytes(suggested_name: AzString, mime: AzString, bytes: azul_css::U8Vec) -> FilePickerHandle {
    let handle = FilePickerHandle::new_pending();
    #[cfg(target_os = "ios")]
    ios::dispatch_export(handle.clone(), suggested_name, mime, bytes);
    #[cfg(target_os = "android")]
    android::dispatch_export(handle.clone(), suggested_name, mime, bytes);
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    {
        handle.set_status(FilePickerStatus::Cancelled);
    }
    handle
}

/// Marks `handle` failed with `reason` and logs a warning so callers receive an explicit error.
#[cfg(any(target_os = "ios", target_os = "android"))]
fn fail(handle: &FilePickerHandle, reason: &str) {
    crate::plog_warn!("[file_picker] {reason}");
    handle.set_status(FilePickerStatus::Error(AzString::from(reason)));
}

/// Why a phone answers a save request with an error: said once, here, so the apps and the tests read the same words.
pub const IOS_SAVE_UNAVAILABLE: &str =
    "saving to a place the user chooses is not available on iOS yet (the request was not shown and nothing was written)";
/// See [`IOS_SAVE_UNAVAILABLE`].
pub const ANDROID_SAVE_UNAVAILABLE: &str =
    "saving to a place the user chooses is not available on Android yet (the request was not shown and nothing was written)";
/// Why Android answers a folder request with an error.
pub const ANDROID_FOLDER_UNAVAILABLE: &str =
    "a folder on Android is a permission grant, not a path: ask for it with FileDialog::open_folder (the request was not shown)";
