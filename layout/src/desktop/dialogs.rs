//! The dialogs of the system: message boxes, files and folders, colours.
//!
//! The file and colour dialogs open inside this process and answer later, through the request queue ([`super::native_dialog`]). A
//! message box waits for the person. On Android and iOS a message box returns its default answer at once
//! and shows no window; the types are the same everywhere.

use azul_core::{refany::RefAny, task::RequestId};
use azul_css::{
    corety::OptionString,
    impl_option,
    props::basic::color::{ColorU, OptionColorU},
    AzString, OptionStringVec, StringVec, U8Vec,
};

#[cfg(not(any(target_os = "android", target_os = "ios")))]
use super::{
    ask,
    file_picker::{PickOp, PickRequest},
    message_box::{Buttons, Message},
    native_dialog::{self, ColorRequest, DialogAnswer},
};
use crate::{
    callbacks::ResumeCallback,
    file::{FilePath, FilePathVec, OptionFilePath},
    request,
};

/// The message boxes of the system.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
#[repr(C)]
#[allow(clippy::pub_underscore_fields)] // _reserved: FFI/api.json static-namespace placeholder
                                        // field
pub struct MsgBox {
    /// Placeholder byte reserved for C ABI struct compatibility (zero in normal use).
    pub _reserved: u8,
}

/// The file dialogs of the system.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
#[repr(C)]
#[allow(clippy::pub_underscore_fields)] // _reserved: FFI/api.json static-namespace placeholder
                                        // field
pub struct FileDialog {
    /// Placeholder byte reserved for C ABI struct compatibility (zero in normal use).
    pub _reserved: u8,
}

/// The colour dialog of the system.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
#[repr(C)]
#[allow(clippy::pub_underscore_fields)] // _reserved: FFI/api.json static-namespace placeholder
                                        // field
pub struct ColorPickerDialog {
    /// Placeholder byte reserved for C ABI struct compatibility (zero in normal use).
    pub _reserved: u8,
}

/// Result of an Ok/Cancel message box.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
#[repr(C)]
pub enum OkCancel {
    /// User confirmed by clicking OK.
    Ok,
    /// User dismissed or clicked Cancel.
    Cancel,
}

/// Result of a Yes/No message box.
#[derive(Debug, Copy, Clone, Eq, PartialEq, Hash)]
#[repr(C)]
pub enum YesNo {
    /// User clicked the Yes button.
    Yes,
    /// User clicked the No / close button.
    No,
}

/// Icon to display in the message box.
#[derive(Debug, Copy, Clone, Eq, PartialEq, Hash)]
#[repr(C)]
pub enum MsgBoxIcon {
    /// Informational icon.
    Info,
    /// Warning triangle icon.
    Warning,
    /// Error/stop icon.
    Error,
    /// Question-mark prompt icon.
    Question,
}

impl Default for MsgBox {
    fn default() -> Self {
        Self::new()
    }
}

impl MsgBox {
    /// Returns a zero-initialized handle. The struct only exists so the FFI layer can hang static methods off it.
    ///
    /// # Returns
    ///
    /// A newly constructed `MsgBox` instance ready for configuration or use.
    #[must_use]
    pub const fn new() -> Self {
        Self { _reserved: 0 }
    }

    /// Shows a message with an OK button and waits for the person.
    ///
    /// The window stands still until then: a question inside the app is a `Dialog` widget. Where the system has no message box (Linux),
    /// the message goes to stderr.
    ///
    /// # Arguments
    ///
    /// * `title` - Human-readable title string (for example `"Preferences"`).
    /// * `message` - Message string (for example `"Hello"`).
    /// * `icon` - Icon parameter (`MsgBoxIcon`, passed as `MsgBoxIcon`).
    // owned C-ABI dialog types (AzString/MsgBoxIcon) are passed by value per the azul FFI
    // / api.json convention; taking them by reference would break the exported signature.
    #[allow(clippy::needless_pass_by_value)]
    pub fn ok(title: AzString, message: AzString, icon: MsgBoxIcon) {
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        {
            let _pressed = ask_message(&title, &message, icon, Buttons::Ok);
        }
        #[cfg(any(target_os = "android", target_os = "ios"))]
        {
            let _ = (title, message, icon);
        }
    }

    /// Show an Ok/Cancel message box and return which button the user pressed.
    ///
    /// # Arguments
    ///
    /// * `title` - Human-readable title string (for example `"Preferences"`).
    /// * `message` - Message string (for example `"Hello"`).
    /// * `icon` - Icon parameter (`MsgBoxIcon`, passed as `MsgBoxIcon`).
    /// * `default` - Default parameter (`OkCancel`, passed as `OkCancel`).
    ///
    /// # Returns
    ///
    /// Resulting `OkCancel` value from `MsgBox::ok_cancel`.
    // owned C-ABI dialog types passed by value per the azul FFI / api.json convention.
    #[allow(clippy::needless_pass_by_value)]
    #[must_use]
    pub fn ok_cancel(
        title: AzString,
        message: AzString,
        icon: MsgBoxIcon,
        default: OkCancel,
    ) -> OkCancel {
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        {
            match ask_message(&title, &message, icon, Buttons::OkCancel) {
                DialogAnswer::Chosen(()) => OkCancel::Ok,
                DialogAnswer::Cancelled => OkCancel::Cancel,
                DialogAnswer::NoDialog(_) | DialogAnswer::Failed(_) => default,
            }
        }
        #[cfg(any(target_os = "android", target_os = "ios"))]
        {
            let _ = (title, message, icon);
            default
        }
    }

    /// Show a Yes/No message box and return which button the user pressed.
    ///
    /// # Arguments
    ///
    /// * `title` - Human-readable title string (for example `"Preferences"`).
    /// * `message` - Message string (for example `"Hello"`).
    /// * `icon` - Icon parameter (`MsgBoxIcon`, passed as `MsgBoxIcon`).
    /// * `default` - Default parameter (`YesNo`, passed as `YesNo`).
    ///
    /// # Returns
    ///
    /// Resulting `YesNo` value from `MsgBox::yes_no`.
    // owned C-ABI dialog types passed by value per the azul FFI / api.json convention.
    #[allow(clippy::needless_pass_by_value)]
    #[must_use]
    pub fn yes_no(title: AzString, message: AzString, icon: MsgBoxIcon, default: YesNo) -> YesNo {
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        {
            match ask_message(&title, &message, icon, Buttons::YesNo) {
                DialogAnswer::Chosen(()) => YesNo::Yes,
                DialogAnswer::Cancelled => YesNo::No,
                DialogAnswer::NoDialog(_) | DialogAnswer::Failed(_) => default,
            }
        }
        #[cfg(any(target_os = "android", target_os = "ios"))]
        {
            let _ = (title, message, icon);
            default
        }
    }

    /// Convenience: Ok-only message box titled "Info" with an info icon.
    ///
    /// # Arguments
    ///
    /// * `content` - Content string (for example `"Hello"`).
    pub fn info(content: AzString) {
        Self::ok(AzString::from("Info"), content, MsgBoxIcon::Info);
    }
}

/// Shows a message box. Without one, or when it fails, the message and the reason go to stderr, so that the text is not lost.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn ask_message(title: &AzString, message: &AzString, icon: MsgBoxIcon, buttons: Buttons) -> DialogAnswer<()> {
    let answer = native_dialog::message(Message { title: title.as_str(), text: message.as_str(), icon, buttons });
    if let DialogAnswer::NoDialog(why) | DialogAnswer::Failed(why) = &answer {
        eprintln!("{}: {}\n[azul][dialog] {why}", title.as_str(), message.as_str());
    }
    answer
}

impl Default for ColorPickerDialog {
    fn default() -> Self {
        Self::new()
    }
}

impl ColorPickerDialog {
    /// Returns a zero-initialized handle. The struct only exists so the FFI layer can hang static methods off it.
    ///
    /// # Returns
    ///
    /// A newly constructed `ColorPickerDialog` instance ready for configuration or use.
    #[must_use]
    pub const fn new() -> Self {
        Self { _reserved: 0 }
    }

    /// Opens the system color picker and invokes `on_result` with a `ColorPickResult`.
    ///
    /// # Arguments
    ///
    /// * `title` - Human-readable title string (for example `"Preferences"`).
    /// * `default_value` - Optional `OptionColorU` specifying default value (pass `None` to use the default or omit).
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `on_result` - Callback of type `ResumeCallback` invoked by `ColorPickerDialog::open` (`ResumeCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Resulting `RequestId` value from `ColorPickerDialog::open`.
    // owned C-ABI dialog types passed by value per the azul FFI / api.json convention.
    #[allow(clippy::needless_pass_by_value)]
    #[must_use]
    pub fn open(
        title: AzString,
        default_value: OptionColorU,
        data: RefAny,
        on_result: ResumeCallback,
    ) -> RequestId {
        match request::mock::take_color_pick() {
            request::mock::Answer::NotArmed => {}
            request::mock::Answer::Mocked(color) => {
                return request::complete(
                    data,
                    on_result,
                    ColorPickResult::new(color.into()),
                );
            }
            request::mock::Answer::Unmocked => {
                return request::complete(
                    data,
                    on_result,
                    ColorPickResult::new(OptionColorU::None),
                );
            }
        }
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        {
            let start = default_value.into_option().map_or([0, 0, 0], |c| [c.r, c.g, c.b]);
            let dialog = native_dialog::color(ColorRequest { title: title.as_str().to_string(), start });
            request::defer(data, on_result, Box::new(move || dialog.poll().map(color_result).map(RefAny::new)))
        }
        #[cfg(any(target_os = "android", target_os = "ios"))]
        {
            let _ = (title, default_value);
            request::complete(data, on_result, ColorPickResult::failed(AzString::from("A phone has no colour dialog.")))
        }
    }
}

/// The answer of a colour dialog.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn color_result(answer: DialogAnswer<[u8; 3]>) -> ColorPickResult {
    match answer.into_result() {
        Ok(color) => ColorPickResult::new(color.map(|[r, g, b]| ColorU { r, g, b, a: ColorU::ALPHA_OPAQUE }).into()),
        Err(why) => ColorPickResult::failed(AzString::from(why)),
    }
}

// ============================================================================
// Resumable dialog results
// ============================================================================
//
// Every `FileDialog` / `ColorPickerDialog` request resumes its
// `ResumeCallback` with one of these structs, type-erased into a `RefAny`;
// the static `downcast(result)` accessor is the binding-portable way back
// to the typed value.

/// Result of `FileDialog::open_file` or `FileDialog::open_directory`, where `path` is `None` on cancellation or error and `error` describes failures (`None` on selection or cancellation).
#[derive(Debug, Clone, PartialEq, Eq)]
#[repr(C)]
pub struct FileOpenResult {
    /// Selected file path, or `None` if the user cancelled or the dialog failed.
    pub path: OptionFilePath,
    /// Why there is no `path` although the user did not cancel; `None` after a pick and after a cancel.
    pub error: OptionString,
}

impl_option!(
    FileOpenResult,
    OptionFileOpenResult,
    copy = false,
    [Debug, Clone, PartialEq, Eq]
);

impl FileOpenResult {
    /// Downcast the `result` `RefAny` delivered to a `ResumeCallback`.
    ///
    /// # Arguments
    ///
    /// * `result` - Result parameter (`RefAny`, for example `RefAny::new(MyState::default())`).
    ///
    /// # Returns
    ///
    /// `OptionFileOpenResult::Some(FileOpenResult)` when available, or `OptionFileOpenResult::None` if absent.
    #[must_use]
    pub fn downcast(mut result: RefAny) -> OptionFileOpenResult {
        result.downcast_ref::<Self>().map(|r| r.clone()).into()
    }

    /// A pick (`Some`) or a cancel (`None`): no error.
    pub(crate) const fn new(path: OptionFilePath) -> Self {
        Self {
            path,
            error: OptionString::None,
        }
    }

    /// The dialog failed: no path and the reason, which is NOT a cancel.
    pub(crate) const fn failed(reason: AzString) -> Self {
        Self {
            path: OptionFilePath::None,
            error: OptionString::Some(reason),
        }
    }
}

/// Result of `FileDialog::open_multiple_files`. `paths` is empty if the
/// user cancelled or the dialog failed; `error` says which.
#[derive(Debug, Clone, PartialEq)]
#[repr(C)]
pub struct FileOpenMultiResult {
    /// List of selected file paths (empty if the user cancelled or the dialog failed).
    pub paths: FilePathVec,
    /// Why there are no `paths` although the user did not cancel; `None` after a pick and after a cancel.
    pub error: OptionString,
}

impl_option!(
    FileOpenMultiResult,
    OptionFileOpenMultiResult,
    copy = false,
    [Debug, Clone, PartialEq]
);

impl FileOpenMultiResult {
    /// Downcast the `result` `RefAny` delivered to a `ResumeCallback`.
    ///
    /// # Arguments
    ///
    /// * `result` - Result parameter (`RefAny`, for example `RefAny::new(MyState::default())`).
    ///
    /// # Returns
    ///
    /// `OptionFileOpenMultiResult::Some(FileOpenMultiResult)` when available, or `OptionFileOpenMultiResult::None` if absent.
    #[must_use]
    pub fn downcast(mut result: RefAny) -> OptionFileOpenMultiResult {
        result.downcast_ref::<Self>().map(|r| r.clone()).into()
    }

    /// A pick (some paths) or a cancel (none): no error.
    pub(crate) const fn new(paths: FilePathVec) -> Self {
        Self {
            paths,
            error: OptionString::None,
        }
    }

    /// The dialog failed: no paths and the reason, which is NOT a cancel.
    pub(crate) const fn failed(reason: AzString) -> Self {
        Self {
            paths: FilePathVec::from_vec(Vec::new()),
            error: OptionString::Some(reason),
        }
    }
}

/// Result of `FileDialog::open_folder`. `locator` is the folder the person chose, as `CallbackInfo::documents` takes it.
///
/// It is a path on a desktop and on iOS, and a `content://` tree URI of a folder the person granted on Android (the grant is kept,
/// so the folder can be listed again after a restart). `locator` is `None` when the person cancelled or the dialog failed; `error`
/// says which (it is `None` after a pick and after a cancel).
#[derive(Debug, Clone, PartialEq, Eq)]
#[repr(C)]
pub struct FolderPickResult {
    pub locator: OptionString,
    /// Why there is no `locator` although the person did not cancel; `None` after a pick and after a cancel.
    pub error: OptionString,
}

impl_option!(
    FolderPickResult,
    OptionFolderPickResult,
    copy = false,
    [Debug, Clone, PartialEq, Eq]
);

impl FolderPickResult {
    /// Downcast the `result` `RefAny` delivered to a `ResumeCallback`.
    #[must_use]
    pub fn downcast(mut result: RefAny) -> OptionFolderPickResult {
        result.downcast_ref::<Self>().map(|r| r.clone()).into()
    }

    /// A pick (`Some`) or a cancel (`None`): no error.
    pub(crate) const fn new(locator: OptionString) -> Self {
        Self {
            locator,
            error: OptionString::None,
        }
    }

    /// The dialog failed: no folder, and the reason (not a cancel).
    pub(crate) const fn failed(reason: AzString) -> Self {
        Self {
            locator: OptionString::None,
            error: OptionString::Some(reason),
        }
    }
}

/// Result of `FileDialog::export_bytes`. `saved_as` is the name the file was saved under.
///
/// The person may have changed the name the app suggested; the place is theirs and is not reported. `saved_as` is `None` when the
/// person cancelled or the export failed; `error` says which (it is `None` after a save and after a cancel). `saved_as` is `Some`
/// only after the bytes were written where the person chose.
#[derive(Debug, Clone, PartialEq, Eq)]
#[repr(C)]
pub struct ExportResult {
    pub saved_as: OptionString,
    /// Why nothing was saved although the person did not cancel; `None` after a save and after a cancel.
    pub error: OptionString,
}

impl_option!(
    ExportResult,
    OptionExportResult,
    copy = false,
    [Debug, Clone, PartialEq, Eq]
);

impl ExportResult {
    /// Downcast the `result` `RefAny` delivered to a `ResumeCallback`.
    #[must_use]
    pub fn downcast(mut result: RefAny) -> OptionExportResult {
        result.downcast_ref::<Self>().map(|r| r.clone()).into()
    }

    /// A save (`Some(name)`) or a cancel (`None`): no error.
    pub(crate) const fn new(saved_as: OptionString) -> Self {
        Self {
            saved_as,
            error: OptionString::None,
        }
    }

    /// The export failed: nothing was saved, and the reason (not a cancel).
    pub(crate) const fn failed(reason: AzString) -> Self {
        Self {
            saved_as: OptionString::None,
            error: OptionString::Some(reason),
        }
    }
}

/// Writes the export to the `path` the person chose: the name it has there, or why it is not there.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub(super) fn written_export(path: &str, bytes: &[u8]) -> ExportResult {
    match crate::file::file_write(path, bytes) {
        Ok(_) => {
            let name = std::path::Path::new(path)
                .file_name()
                .map_or_else(|| path.to_string(), |name| name.to_string_lossy().into_owned());
            ExportResult::new(OptionString::Some(AzString::from(name)))
        }
        Err(why) => ExportResult::failed(why.message),
    }
}

/// Result of `ColorPickerDialog::open`. `color` is `None` when the person cancelled or there was no dialog; `error` says which.
#[derive(Debug, Clone, PartialEq, Eq)]
#[repr(C)]
pub struct ColorPickResult {
    /// Selected RGBA color, or `None` if the user cancelled the color picker.
    pub color: OptionColorU,
    /// Why there is no `color` although the person did not cancel; `None` after a pick and after a cancel.
    pub error: OptionString,
}

impl_option!(
    ColorPickResult,
    OptionColorPickResult,
    copy = false,
    [Debug, Clone, PartialEq, Eq]
);

impl ColorPickResult {
    /// Downcast the `result` `RefAny` delivered to a `ResumeCallback`.
    ///
    /// # Arguments
    ///
    /// * `result` - Result parameter (`RefAny`, for example `RefAny::new(MyState::default())`).
    ///
    /// # Returns
    ///
    /// `OptionColorPickResult::Some(ColorPickResult)` when available, or `OptionColorPickResult::None` if absent.
    #[must_use]
    pub fn downcast(mut result: RefAny) -> OptionColorPickResult {
        result.downcast_ref::<Self>().map(|r| r.clone()).into()
    }

    /// A colour (`Some`) or a cancel (`None`): no error.
    const fn new(color: OptionColorU) -> Self {
        Self {
            color,
            error: OptionString::None,
        }
    }

    /// There was no dialog, or it broke off: the reason (not a cancel).
    const fn failed(reason: AzString) -> Self {
        Self {
            color: OptionColorU::None,
            error: OptionString::Some(reason),
        }
    }
}

/// What kind of write target a `SaveTarget` is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(C)]
pub enum SaveTargetKind {
    /// A real filesystem path (`as_path` is `Some`) - desktop and mobile.
    Path,
    /// A browser File-System-Access handle (Chromium); writes go to the
    /// user's chosen file, `as_path` is `None`.
    WebHandle,
    /// The portable browser fallback: `write_bytes` triggers a download of
    /// the bytes under the suggested name, `as_path` is `None`.
    Download,
}

/// Opaque write target returned by `FileDialog::save_file`.
/// Represents a file path on desktop, or a browser file handle on web (`as_path` returns `None` when unsupported). Use `FileDialog::save_bytes` for simple byte exports.
#[derive(Debug, Clone, PartialEq, Eq)]
#[repr(C)]
pub struct SaveTarget {
    /// Backing destination kind (`Path` on desktop, `WebHandle` or `Download` on web).
    pub kind: SaveTargetKind,
    /// Filesystem path chosen by the user for `SaveTargetKind::Path`, or `None` for web targets.
    pub path: OptionFilePath,
    /// Identifies the browser-side handle for `WebHandle` targets; `0` otherwise.
    pub handle_id: u64,
}

impl_option!(
    SaveTarget,
    OptionSaveTarget,
    copy = false,
    [Debug, Clone, PartialEq, Eq]
);

impl SaveTarget {
    /// Write `bytes` to the target. Fire-and-forget: `true` means the write was
    /// performed (desktop) or scheduled (web); durability is not implied.
    ///
    /// # Arguments
    ///
    /// * `bytes` - Raw byte slice/buffer (`U8Vec`, for example `b"\x89PNG..."`).
    ///
    /// # Returns
    ///
    /// `true` if `write_bytes` succeeded or matched, or `false` otherwise.
    #[must_use]
    pub fn write_bytes(&self, bytes: U8Vec) -> bool {
        match self.kind {
            SaveTargetKind::Path => match self.path.as_ref() {
                Some(p) => crate::file::file_write(p.as_str(), bytes.as_ref()).is_ok(),
                None => false,
            },
            // Browser handles are serviced by the web host, never by native code.
            SaveTargetKind::WebHandle | SaveTargetKind::Download => false,
        }
    }

    /// The real path behind the target, or `None` on the browser fallbacks.
    ///
    /// # Returns
    ///
    /// `OptionFilePath::Some(FilePath)` when available, or `OptionFilePath::None` if absent.
    #[must_use]
    pub fn as_path(&self) -> OptionFilePath {
        self.path.clone()
    }
}

/// Result of `FileDialog::save_file`. `target` is `None` if the user
/// cancelled or the dialog failed; `error` says which.
#[derive(Debug, Clone, PartialEq, Eq)]
#[repr(C)]
pub struct SaveTargetResult {
    /// Selected save target, or `None` if the user cancelled or the dialog failed.
    pub target: OptionSaveTarget,
    /// Why there is no `target` although the user did not cancel; `None` after a pick and after a cancel.
    pub error: OptionString,
}

impl_option!(
    SaveTargetResult,
    OptionSaveTargetResult,
    copy = false,
    [Debug, Clone, PartialEq, Eq]
);

impl SaveTargetResult {
    /// Downcast the `result` `RefAny` delivered to a `ResumeCallback`.
    ///
    /// # Arguments
    ///
    /// * `result` - Result parameter (`RefAny`, for example `RefAny::new(MyState::default())`).
    ///
    /// # Returns
    ///
    /// `OptionSaveTargetResult::Some(SaveTargetResult)` when available, or `OptionSaveTargetResult::None` if absent.
    #[must_use]
    pub fn downcast(mut result: RefAny) -> OptionSaveTargetResult {
        result.downcast_ref::<Self>().map(|r| r.clone()).into()
    }

    /// A target (`Some`) or a cancel (`None`): no error.
    pub(crate) const fn new(target: OptionSaveTarget) -> Self {
        Self {
            target,
            error: OptionString::None,
        }
    }

    /// The dialog failed: no target and the reason, which is NOT a cancel.
    pub(crate) const fn failed(reason: AzString) -> Self {
        Self {
            target: OptionSaveTarget::None,
            error: OptionString::Some(reason),
        }
    }
}

/// Turns a picker status into the [`FileOpenResult`] the resumable API
/// delivers; `None` while the picker is still open. Multiple selections
/// collapse to the first path here (single-file request). An `Error` is a
/// FAILURE with its reason, never a cancel.
#[cfg(any(target_os = "android", target_os = "ios", test))]
pub(crate) fn open_result_from_status(status: FilePickerStatus) -> Option<FileOpenResult> {
    Some(match status {
        FilePickerStatus::Pending => return None,
        FilePickerStatus::Selected(p) => FileOpenResult::new(OptionFilePath::Some(FilePath::new(p))),
        FilePickerStatus::SelectedMultiple(v) => {
            FileOpenResult::new(v.as_ref().first().cloned().map(FilePath::new).into())
        }
        FilePickerStatus::Cancelled => FileOpenResult::new(OptionFilePath::None),
        FilePickerStatus::Error(reason) => FileOpenResult::failed(reason),
    })
}

/// [`open_result_from_status`] for a request for several files.
#[cfg(any(target_os = "android", target_os = "ios", test))]
pub(crate) fn multi_result_from_status(status: FilePickerStatus) -> Option<FileOpenMultiResult> {
    let paths = match status {
        FilePickerStatus::Pending => return None,
        FilePickerStatus::Selected(p) => vec![FilePath::new(p)],
        FilePickerStatus::SelectedMultiple(v) => {
            v.as_ref().iter().cloned().map(FilePath::new).collect()
        }
        FilePickerStatus::Cancelled => Vec::new(),
        FilePickerStatus::Error(reason) => return Some(FileOpenMultiResult::failed(reason)),
    };
    Some(FileOpenMultiResult::new(FilePathVec::from_vec(paths)))
}

/// [`open_result_from_status`] for a folder: the locator the picker answered (a granted tree on Android, a security-scoped path on iOS).
#[cfg(any(target_os = "android", target_os = "ios", test))]
pub(crate) fn folder_result_from_status(status: FilePickerStatus) -> Option<FolderPickResult> {
    Some(match status {
        FilePickerStatus::Pending => return None,
        FilePickerStatus::Selected(locator) => FolderPickResult::new(OptionString::Some(locator)),
        FilePickerStatus::SelectedMultiple(v) => FolderPickResult::new(v.as_ref().first().cloned().into()),
        FilePickerStatus::Cancelled => FolderPickResult::new(OptionString::None),
        FilePickerStatus::Error(reason) => FolderPickResult::failed(reason),
    })
}

/// [`open_result_from_status`] for an export: the name the file was saved under (the picker's answer after the bytes were written).
#[cfg(any(target_os = "android", target_os = "ios", test))]
pub(crate) fn export_result_from_status(status: FilePickerStatus) -> Option<ExportResult> {
    Some(match status {
        FilePickerStatus::Pending => return None,
        FilePickerStatus::Selected(name) => ExportResult::new(OptionString::Some(name)),
        FilePickerStatus::SelectedMultiple(v) => ExportResult::new(v.as_ref().first().cloned().into()),
        FilePickerStatus::Cancelled => ExportResult::new(OptionString::None),
        FilePickerStatus::Error(reason) => ExportResult::failed(reason),
    })
}

/// [`open_result_from_status`] for where to save: the target is the path the picker answered.
#[cfg(any(target_os = "android", target_os = "ios", test))]
pub(crate) fn save_result_from_status(status: FilePickerStatus) -> Option<SaveTargetResult> {
    let to_target = |p: AzString| SaveTarget {
        kind: SaveTargetKind::Path,
        path: OptionFilePath::Some(FilePath::new(p)),
        handle_id: 0,
    };
    Some(match status {
        FilePickerStatus::Pending => return None,
        FilePickerStatus::Selected(p) => SaveTargetResult::new(OptionSaveTarget::Some(to_target(p))),
        FilePickerStatus::SelectedMultiple(v) => {
            SaveTargetResult::new(v.as_ref().first().cloned().map(to_target).into())
        }
        FilePickerStatus::Cancelled => SaveTargetResult::new(OptionSaveTarget::None),
        FilePickerStatus::Error(reason) => SaveTargetResult::failed(reason),
    })
}

/// File extension filters and a display label used by file dialogs.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd)]
#[repr(C)]
pub struct FileTypeList {
    /// Accepted file extensions or MIME filters (for example `["png", "jpg"]`).
    pub document_types: StringVec,
    /// Human-readable filter description displayed in the file dialog (for example `"Image files"`).
    pub document_descriptor: AzString,
}

impl_option!(
    FileTypeList,
    OptionFileTypeList,
    copy = false,
    [Debug, Clone, PartialEq, Eq, PartialOrd]
);

/// A request as the pickers are asked it: the provider gets it as its
/// request line, the system's dialog is built from it when it answers.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn pick_request(
    op: PickOp,
    title: &AzString,
    default_location: &OptionString,
    filter: &OptionFileTypeList,
) -> PickRequest {
    PickRequest {
        op,
        title: title.as_str().to_string(),
        default_location: default_location
            .as_option()
            .map(|p| p.as_str().to_string()),
        filters: filter
            .as_option()
            .map_or_default(|f| {
                vec![(
                    f.document_descriptor.as_str().to_string(),
                    f.document_types
                        .as_ref()
                        .iter()
                        .map(|t| t.as_str().to_string())
                        .collect(),
                )]
            }),
    }
}

impl Default for FileDialog {
    fn default() -> Self {
        Self::new()
    }
}

impl FileDialog {
    /// Returns a zero-initialized handle. The struct only exists so the FFI layer can hang static methods off it.
    ///
    /// # Returns
    ///
    /// A newly constructed `FileDialog` instance ready for configuration or use.
    #[must_use]
    pub const fn new() -> Self {
        Self { _reserved: 0 }
    }

    /// Opens a single-file picker and invokes `on_result` with a `FileOpenResult` (`path` is `None` if cancelled).
    /// On web, pickers require a user gesture; requests outside one resolve with `path: None`.
    ///
    /// # Arguments
    ///
    /// * `title` - Human-readable title string (for example `"Preferences"`).
    /// * `default_path` - Optional `OptionString` specifying default path (pass `None` to use the default or omit).
    /// * `filter_list` - Optional `OptionFileTypeList` specifying filter list (pass `None` to use the default or omit).
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `on_result` - Callback of type `ResumeCallback` invoked by `FileDialog::open_file` (`ResumeCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Resulting `RequestId` value from `FileDialog::open_file`.
    // owned C-ABI dialog types passed by value per the azul FFI / api.json convention.
    #[allow(clippy::needless_pass_by_value)]
    #[must_use]
    pub fn open_file(
        title: AzString,
        default_path: OptionString,
        filter_list: OptionFileTypeList,
        data: RefAny,
        on_result: ResumeCallback,
    ) -> RequestId {
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        {
            let pick = pick_request(PickOp::Open, &title, &default_path, &filter_list);
            ask::files(pick, data, on_result, ask::opened)
        }
        #[cfg(any(target_os = "android", target_os = "ios"))]
        {
            // Under an e2e run the picker is answered from the mock store (or
            // resolves as cancelled, loudly); a real dialog would hang the test.
            match request::mock::take_file_open("FileDialog::open_file") {
                request::mock::Answer::NotArmed => {}
                request::mock::Answer::Mocked(path) => {
                    return request::complete(
                        data,
                        on_result,
                        FileOpenResult::new(path.map(FilePath::new).into()),
                    );
                }
                request::mock::Answer::Unmocked => {
                    return request::complete(
                        data,
                        on_result,
                        FileOpenResult::new(OptionFilePath::None),
                    );
                }
            }
            match FILE_PICKER_BACKEND.get() {
                Some(backend) => {
                    let handle = (backend.open_file)(
                        title,
                        default_path,
                        filter_patterns(filter_list),
                        false,
                    );
                    request::defer(
                        data,
                        on_result,
                        Box::new(move || open_result_from_status(handle.poll()).map(RefAny::new)),
                    )
                }
                // A build that installed no picker: resolve as a failure that says so
                // instead of leaving the request open forever (a cancel is what a person does).
                None => request::complete(data, on_result, open_without_backend("file")),
            }
        }
    }

    /// Opens a directory picker and invokes `on_result` with a `FileOpenResult` (`path` is `None` if cancelled).
    /// On web, non-Chromium browsers fall back to a read-only virtual snapshot of the selected directory.
    ///
    /// # Arguments
    ///
    /// * `title` - Human-readable title string (for example `"Preferences"`).
    /// * `default_path` - Optional `OptionString` specifying default path (pass `None` to use the default or omit).
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `on_result` - Callback of type `ResumeCallback` invoked by `FileDialog::open_directory` (`ResumeCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Resulting `RequestId` value from `FileDialog::open_directory`.
    // owned C-ABI dialog types passed by value per the azul FFI / api.json convention.
    #[allow(clippy::needless_pass_by_value)]
    #[must_use]
    pub fn open_directory(
        title: AzString,
        default_path: OptionString,
        data: RefAny,
        on_result: ResumeCallback,
    ) -> RequestId {
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        {
            let pick = pick_request(PickOp::OpenDirectory, &title, &default_path, &OptionFileTypeList::None);
            ask::files(pick, data, on_result, ask::opened)
        }
        #[cfg(any(target_os = "android", target_os = "ios"))]
        {
            match request::mock::take_file_open("FileDialog::open_directory") {
                request::mock::Answer::NotArmed => {}
                request::mock::Answer::Mocked(path) => {
                    return request::complete(
                        data,
                        on_result,
                        FileOpenResult::new(path.map(FilePath::new).into()),
                    );
                }
                request::mock::Answer::Unmocked => {
                    return request::complete(
                        data,
                        on_result,
                        FileOpenResult::new(OptionFilePath::None),
                    );
                }
            }
            match FILE_PICKER_BACKEND.get() {
                Some(backend) => {
                    let handle = (backend.open_directory)(title, default_path);
                    request::defer(
                        data,
                        on_result,
                        Box::new(move || open_result_from_status(handle.poll()).map(RefAny::new)),
                    )
                }
                None => request::complete(data, on_result, open_without_backend("folder")),
            }
        }
    }

    /// Lets the person choose a folder the app may use again later and resumes `on_result` with a `FolderPickResult`.
    ///
    /// The result's `locator` is what `CallbackInfo::documents` takes (`None` if cancelled or failed; `error` says which). On Android
    /// a folder is a permission grant, not a path: the system's tree picker is shown and the grant is kept, so the folder is in
    /// `Documents::places()` after a restart until the person takes it back or the app forgets it. On iOS and on a desktop the
    /// locator is the folder's path. Same contract as `open_file`.
    ///
    /// # Arguments
    ///
    /// * `title` - Title of the dialog (for example `"Choose a folder"`).
    /// * `default_path` - Optional `OptionString` naming the folder the picker opens in (pass `None` for the system's choice).
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `on_result` - Callback of type `ResumeCallback` invoked with the `FolderPickResult` (`ResumeCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Resulting `RequestId` value from `FileDialog::open_folder`.
    // owned C-ABI dialog types passed by value per the azul FFI / api.json convention.
    #[allow(clippy::needless_pass_by_value)]
    #[must_use]
    pub fn open_folder(
        title: AzString,
        default_path: OptionString,
        data: RefAny,
        on_result: ResumeCallback,
    ) -> RequestId {
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        {
            let pick = pick_request(PickOp::OpenDirectory, &title, &default_path, &OptionFileTypeList::None);
            ask::files(pick, data, on_result, ask::folder)
        }
        #[cfg(any(target_os = "android", target_os = "ios"))]
        {
            match request::mock::take_file_open("FileDialog::open_folder") {
                request::mock::Answer::NotArmed => {}
                request::mock::Answer::Mocked(path) => {
                    return request::complete(
                        data,
                        on_result,
                        FolderPickResult::new(path.map(AzString::from).into()),
                    );
                }
                request::mock::Answer::Unmocked => {
                    return request::complete(data, on_result, FolderPickResult::new(OptionString::None));
                }
            }
            match FILE_PICKER_BACKEND.get() {
                Some(backend) => {
                    let handle = (backend.open_folder)(title, default_path);
                    request::defer(
                        data,
                        on_result,
                        Box::new(move || folder_result_from_status(handle.poll()).map(RefAny::new)),
                    )
                }
                None => request::complete(data, on_result, folder_without_backend()),
            }
        }
    }

    /// Lets the person choose where to save `bytes` and resumes `on_result` with an `ExportResult`.
    ///
    /// This is the portable "Export" / "Save as" of an app that has the bytes in memory (a rendered PDF, an image, a document). The
    /// result's `saved_as` is the name the bytes were saved under, given only after they were written where the person chose; a
    /// cancel and a failure are different answers (`error`). Unlike `save_bytes`, which answers a bool at once and does nothing on a
    /// phone, this works on a phone: Android shows the system's "save as" and writes through the document it created, iOS shows the
    /// export picker.
    ///
    /// # Arguments
    ///
    /// * `suggested_name` - File name proposed in the dialog (a name, not a path, for example `"report.pdf"`).
    /// * `mime` - MIME type of `bytes`; an empty string means the type of the name's extension.
    /// * `bytes` - The content to write (`U8Vec`).
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `on_result` - Callback of type `ResumeCallback` invoked with the `ExportResult` (`ResumeCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Resulting `RequestId` value from `FileDialog::export_bytes`.
    // owned C-ABI dialog types passed by value per the azul FFI / api.json convention.
    #[allow(clippy::needless_pass_by_value)]
    #[must_use]
    pub fn export_bytes(
        suggested_name: AzString,
        mime: AzString,
        bytes: U8Vec,
        data: RefAny,
        on_result: ResumeCallback,
    ) -> RequestId {
        // An e2e run records the export instead of showing a dialog; the scenario reads it back with `assert_saved_file`.
        if let Some(accepted) = request::mock::record_saved_file(&suggested_name, &mime, bytes.as_ref()) {
            let saved = accepted.then(|| suggested_name.clone());
            return request::complete(data, on_result, ExportResult::new(saved.into()));
        }
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        {
            drop(mime);
            ask::export(suggested_name.as_str(), bytes, data, on_result)
        }
        #[cfg(any(target_os = "android", target_os = "ios"))]
        {
            match FILE_PICKER_BACKEND.get() {
                Some(backend) => {
                    let handle = (backend.export_bytes)(suggested_name, mime, bytes);
                    request::defer(
                        data,
                        on_result,
                        Box::new(move || export_result_from_status(handle.poll()).map(RefAny::new)),
                    )
                }
                None => request::complete(data, on_result, export_without_backend()),
            }
        }
    }

    /// Open multiple files and resume `on_result` with a `FileOpenMultiResult` (`paths`
    /// is empty if the user cancelled). Same contract as `open_file`.
    ///
    /// # Arguments
    ///
    /// * `title` - Human-readable title string (for example `"Preferences"`).
    /// * `default_path` - Optional `OptionString` specifying default path (pass `None` to use the default or omit).
    /// * `filter_list` - Optional `OptionFileTypeList` specifying filter list (pass `None` to use the default or omit).
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `on_result` - Callback of type `ResumeCallback` invoked by `FileDialog::open_multiple_files` (`ResumeCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Resulting `RequestId` value from `FileDialog::open_multiple_files`.
    // owned C-ABI dialog types passed by value per the azul FFI / api.json convention.
    #[allow(clippy::needless_pass_by_value)]
    #[must_use]
    pub fn open_multiple_files(
        title: AzString,
        default_path: OptionString,
        filter_list: OptionFileTypeList,
        data: RefAny,
        on_result: ResumeCallback,
    ) -> RequestId {
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        {
            let pick = pick_request(PickOp::OpenMultiple, &title, &default_path, &filter_list);
            ask::files(pick, data, on_result, ask::opened_many)
        }
        #[cfg(any(target_os = "android", target_os = "ios"))]
        {
            match request::mock::take_file_open_multi() {
                request::mock::Answer::NotArmed => {}
                request::mock::Answer::Mocked(paths) => {
                    let paths = paths.into_iter().map(FilePath::new).collect::<Vec<_>>();
                    return request::complete(
                        data,
                        on_result,
                        FileOpenMultiResult::new(FilePathVec::from_vec(paths)),
                    );
                }
                request::mock::Answer::Unmocked => {
                    return request::complete(
                        data,
                        on_result,
                        FileOpenMultiResult::new(FilePathVec::from_vec(Vec::new())),
                    );
                }
            }
            match FILE_PICKER_BACKEND.get() {
                Some(backend) => {
                    let handle = (backend.open_file)(
                        title,
                        default_path,
                        filter_patterns(filter_list),
                        true,
                    );
                    request::defer(
                        data,
                        on_result,
                        Box::new(move || multi_result_from_status(handle.poll()).map(RefAny::new)),
                    )
                }
                None => request::complete(data, on_result, multi_without_backend()),
            }
        }
    }

    /// Opens a save-file dialog proposing `suggested_name` and invokes `on_result` with a `SaveTargetResult` (for simple byte exports, prefer `save_bytes`).
    ///
    /// # Arguments
    ///
    /// * `title` - Human-readable title string (for example `"Preferences"`).
    /// * `suggested_name` - Suggested name string (for example `"Hello"`).
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `on_result` - Callback of type `ResumeCallback` invoked by `FileDialog::save_file` (`ResumeCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Resulting `RequestId` value from `FileDialog::save_file`.
    // owned C-ABI dialog types passed by value per the azul FFI / api.json convention.
    #[allow(clippy::needless_pass_by_value)]
    #[must_use]
    pub fn save_file(
        title: AzString,
        suggested_name: AzString,
        data: RefAny,
        on_result: ResumeCallback,
    ) -> RequestId {
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        {
            let suggested = if suggested_name.as_str().is_empty() {
                OptionString::None
            } else {
                OptionString::Some(suggested_name)
            };
            let pick = pick_request(PickOp::Save, &title, &suggested, &OptionFileTypeList::None);
            ask::files(pick, data, on_result, ask::target)
        }
        #[cfg(any(target_os = "android", target_os = "ios"))]
        {
            match request::mock::take_save_file() {
                request::mock::Answer::NotArmed => {}
                request::mock::Answer::Mocked(path) => {
                    let target = path.map(|p| SaveTarget {
                        kind: SaveTargetKind::Path,
                        path: OptionFilePath::Some(FilePath::new(p)),
                        handle_id: 0,
                    });
                    return request::complete(
                        data,
                        on_result,
                        SaveTargetResult::new(target.into()),
                    );
                }
                request::mock::Answer::Unmocked => {
                    return request::complete(
                        data,
                        on_result,
                        SaveTargetResult::new(OptionSaveTarget::None),
                    );
                }
            }
            match FILE_PICKER_BACKEND.get() {
                Some(backend) => {
                    let suggested = if suggested_name.as_str().is_empty() {
                        OptionString::None
                    } else {
                        OptionString::Some(suggested_name)
                    };
                    let handle = (backend.save_file)(title, suggested);
                    request::defer(
                        data,
                        on_result,
                        Box::new(move || save_result_from_status(handle.poll()).map(RefAny::new)),
                    )
                }
                None => request::complete(data, on_result, save_without_backend()),
            }
        }
    }

    /// Prompts the user to save `bytes` under `suggested_name` with MIME type `mime` (triggers a browser download on web).
    ///
    /// It returns at once: `true` says that the dialog was asked for. An app that has to know whether the file was written calls
    /// `export_bytes`.
    ///
    /// On a phone it returns `false` and logs why: the system's "save as" is asynchronous, so a phone app calls `export_bytes`, which
    /// answers once the bytes are written.
    ///
    /// # Arguments
    ///
    /// * `suggested_name` - Suggested name string (for example `"Hello"`).
    /// * `mime` - Mime string (for example `"Hello"`).
    /// * `bytes` - Raw byte slice/buffer (`U8Vec`, for example `b"\x89PNG..."`).
    ///
    /// # Returns
    ///
    /// `true` when the dialog was asked for, `false` on a phone.
    // owned C-ABI dialog types passed by value per the azul FFI / api.json convention.
    #[allow(clippy::needless_pass_by_value)]
    #[must_use]
    pub fn save_bytes(suggested_name: AzString, mime: AzString, bytes: U8Vec) -> bool {
        // An e2e run records the export instead of showing a dialog; the
        // scenario reads it back with `assert_saved_file`.
        if let Some(accepted) =
            request::mock::record_saved_file(&suggested_name, &mime, bytes.as_ref())
        {
            return accepted;
        }
        // The MIME type only matters to the browser (the download's
        // Content-Type); native save dialogs key off the name's extension.
        drop(mime);
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        {
            extern "C" fn said(_: RefAny, _: crate::callbacks::CallbackInfo, result: RefAny) -> azul_core::callbacks::Update {
                if let Some(why) = ExportResult::downcast(result).into_option().and_then(|r| r.error.into_option()) {
                    eprintln!("[azul][dialog] {}", why.as_str());
                }
                azul_core::callbacks::Update::DoNothing
            }
            let on_result = ResumeCallback { cb: said, ctx: azul_core::refany::OptionRefAny::None };
            let _request = ask::export(suggested_name.as_str(), bytes, RefAny::new(()), on_result);
            true
        }
        #[cfg(any(target_os = "android", target_os = "ios"))]
        {
            // The system's export dialog is not behind this call on a phone yet. The one thing it must NEVER do
            // is what it did: write the app's own (private) folder and answer `true` - the user chose no place
            // and cannot find that file. The truth is `false`, and the reason goes to the log.
            drop(bytes);
            eprintln!("[azul][file-dialog] {}", export_unavailable(suggested_name.as_str()));
            false
        }
    }
}

/// Why a request of a phone's file dialog found no picker: no backend is installed. A failure that says so, never a cancel (a cancel is
/// what a person does; a build without the backend did not ask anyone).
#[cfg(any(target_os = "android", target_os = "ios", test))]
fn no_picker_backend(dialog: &str) -> AzString {
    AzString::from(format!("this build has no {dialog} dialog (no file picker backend is installed)"))
}

/// The answer of a file or folder request (`open_file`, `open_directory`) where no picker backend is installed.
#[cfg(any(target_os = "android", target_os = "ios", test))]
pub(crate) fn open_without_backend(dialog: &str) -> FileOpenResult {
    FileOpenResult::failed(no_picker_backend(dialog))
}

/// The answer of `open_multiple_files` where no picker backend is installed.
#[cfg(any(target_os = "android", target_os = "ios", test))]
pub(crate) fn multi_without_backend() -> FileOpenMultiResult {
    FileOpenMultiResult::failed(no_picker_backend("file"))
}

/// The answer of `save_file` where no picker backend is installed.
#[cfg(any(target_os = "android", target_os = "ios", test))]
pub(crate) fn save_without_backend() -> SaveTargetResult {
    SaveTargetResult::failed(no_picker_backend("save"))
}

/// The answer of a folder request (`open_folder`) where no picker backend is installed.
#[cfg(any(target_os = "android", target_os = "ios", test))]
pub(crate) fn folder_without_backend() -> FolderPickResult {
    FolderPickResult::failed(no_picker_backend("folder"))
}

/// The answer of an export request (`export_bytes`) where no picker backend is installed.
#[cfg(any(target_os = "android", target_os = "ios", test))]
pub(crate) fn export_without_backend() -> ExportResult {
    ExportResult::failed(no_picker_backend("export"))
}

/// Why [`FileDialog::save_bytes`] answers `false` on a phone: nothing was written, because there is no dialog yet that
/// lets the user choose where.
#[cfg(any(target_os = "android", target_os = "ios", test))]
pub(crate) fn export_unavailable(suggested_name: &str) -> String {
    let name = if suggested_name.is_empty() { "the file" } else { suggested_name };
    format!(
        "save_bytes: {name} was NOT saved: save_bytes has no dialog on a phone (the app's private folder is not a place \
         the user can reach): export with FileDialog::export_bytes, which asks the user where to save and answers when it is done"
    )
}

// ============================================================================
// Async file picker
// ============================================================================
//
// The pickers of a phone answer through a delegate on the main thread (iOS) or an activity result (Android). So a request
// gets a HANDLE that the backend fills in later, and the request queue polls it. A desktop has its own path (`ask`).
//
// The OS plumbing lives in the dll (`desktop/extra/file_picker/{ios,android}`)
// and cannot be called from here — azul-layout sits below azul-dll — so it is
// REGISTERED, the same way the camera and microphone capture backends are:
// the dll installs a [`FilePickerBackend`] at startup, and
// the resumable `FileDialog::open_file` dispatches to it when one is present.

use std::sync::{Arc, Mutex, OnceLock};

/// Result of polling a [`FilePickerHandle`]. Mirrors the `W3C`
/// `showOpenFilePicker()` promise shape so a web backend lands without API
/// churn.
#[derive(Debug, Clone, PartialEq)]
#[repr(C, u8)]
pub enum FilePickerStatus {
    /// Picker is still on-screen; no user action yet.
    Pending,
    /// User dismissed the picker without selecting anything. Maps to the
    /// `W3C` `<input type="file">` cancel semantics (an empty selection).
    Cancelled,
    /// Single-file picker resolved: the chosen path.
    Selected(AzString),
    /// Multi-file picker resolved. Empty vec means the user dismissed
    /// without picking — equivalent to `Cancelled`.
    SelectedMultiple(StringVec),
    /// Platform-level error (sandbox denial, intent failure, no backend on
    /// this platform, …). The message is user-presentable; the caller is
    /// expected to surface it.
    Error(AzString),
}

/// Shared state behind [`FilePickerHandle`].
///
/// Held in an `Arc<Mutex<…>>` so
/// the OS delegate / activity-result handler can write into it from the UI
/// thread while the layout callback reads it from the engine thread.
#[derive(Debug)]
struct FilePickerInner {
    status: FilePickerStatus,
}

type SharedInner = Mutex<FilePickerInner>;

/// Opaque handle the user holds across event-loop ticks.
///
/// The FFI shape of every engine-resource handle (`Db`, `Pdf`, …): a
/// pointer plus a destructor flag, `#[repr(C)]`. Unlike those, this one is
/// REFERENCE-COUNTED — `ptr` is an `Arc<Mutex<FilePickerInner>>` and every
/// handle owns one strong count — because the OS backend keeps a clone and
/// writes the answer into it later, possibly after the user dropped theirs.
/// A shallow, non-owning clone would be a use-after-free waiting for the
/// picker to dismiss. A null `ptr` (the `Default`) polls as an `Error`.
#[derive(Debug)]
#[repr(C)]
pub struct FilePickerHandle {
    /// `Arc::into_raw` of the shared slot; one strong count per handle.
    pub ptr: *const core::ffi::c_void,
    /// `true` when dropping this handle releases its strong count — every
    /// live handle; `false` only for the null `Default`.
    pub run_destructor: bool,
}

// SAFETY: the only thing behind `ptr` is an `Arc<Mutex<FilePickerInner>>`,
// which is `Send + Sync`; the handle is that `Arc` with its type erased.
unsafe impl Send for FilePickerHandle {}
unsafe impl Sync for FilePickerHandle {}

impl FilePickerHandle {
    /// A fresh handle in `Pending` state. The platform backend retains a
    /// clone, fills in the status on user dismissal, and drops its clone — at
    /// which point only the user-side handle remains.
    #[must_use]
    pub fn new_pending() -> Self {
        Self::with_status(FilePickerStatus::Pending)
    }

    /// A handle that is ALREADY answered: what a platform with no picker returns, with an
    /// `Error`. The first `poll` sees the answer.
    #[must_use]
    pub fn with_status(status: FilePickerStatus) -> Self {
        let arc: Arc<SharedInner> = Arc::new(Mutex::new(FilePickerInner { status }));
        Self {
            ptr: Arc::into_raw(arc).cast::<core::ffi::c_void>(),
            run_destructor: true,
        }
    }

    /// The shared slot, or `None` for the null `Default` handle.
    const fn inner(&self) -> Option<&SharedInner> {
        if self.ptr.is_null() {
            return None;
        }
        // SAFETY: a non-null `ptr` came from `Arc::into_raw` in `with_status`
        // and this handle holds a strong count, so the allocation is alive
        // for as long as `&self` is.
        Some(unsafe { &*self.ptr.cast::<SharedInner>() })
    }

    /// Sync read of the current status. Returns a clone so the caller can
    /// destructure without holding the mutex.
    #[must_use]
    pub fn poll(&self) -> FilePickerStatus {
        match self.inner().map(Mutex::lock) {
            Some(Ok(g)) => g.status.clone(),
            Some(Err(_)) => FilePickerStatus::Error(AzString::from("file picker mutex poisoned")),
            None => FilePickerStatus::Error(AzString::from(
                "null file picker handle (a Default, not one a FileDialog returned)",
            )),
        }
    }

    /// `true` once the picker has been answered (anything but `Pending`).
    #[must_use]
    pub fn is_done(&self) -> bool {
        !matches!(self.poll(), FilePickerStatus::Pending)
    }

    /// Platform-backend write path. Replaces the slot with the latest
    /// status. Idempotent — repeated writes from a flaky delegate keep the
    /// most recent value.
    pub fn set_status(&self, next: FilePickerStatus) {
        if let Some(Ok(mut g)) = self.inner().map(Mutex::lock) {
            g.status = next;
        }
    }
}

impl Clone for FilePickerHandle {
    /// Another owner of the SAME slot — every clone observes the same status
    /// updates. Increments the strong count; the clone releases it on drop.
    fn clone(&self) -> Self {
        if self.ptr.is_null() {
            return Self::default();
        }
        // SAFETY: see `inner`; incrementing while we hold a count is sound.
        unsafe { Arc::increment_strong_count(self.ptr.cast::<SharedInner>()) };
        Self {
            ptr: self.ptr,
            run_destructor: true,
        }
    }
}

impl Default for FilePickerHandle {
    /// The null handle: polls as an `Error`, clones to another null, drops
    /// to nothing. What the FFI hands out for "no handle".
    fn default() -> Self {
        Self {
            ptr: core::ptr::null(),
            run_destructor: false,
        }
    }
}

impl Drop for FilePickerHandle {
    fn drop(&mut self) {
        if self.run_destructor && !self.ptr.is_null() {
            // SAFETY: this handle's own strong count, taken in
            // `with_status` / `clone`, released exactly once here.
            drop(unsafe { Arc::from_raw(self.ptr.cast::<SharedInner>()) });
            self.ptr = core::ptr::null();
            self.run_destructor = false;
        }
    }
}

/// The file pickers of a phone, which the platform's shell installs at startup.
///
/// Each function must return
/// IMMEDIATELY with a `Pending` handle it later resolves from the OS callback.
#[derive(Debug, Clone, Copy)]
pub struct FilePickerBackend {
    /// `(title, default_path, filter patterns, allow_multiple)`.
    pub open_file: fn(AzString, OptionString, OptionStringVec, bool) -> FilePickerHandle,
    /// `(title, default_path)`.
    pub save_file: fn(AzString, OptionString) -> FilePickerHandle,
    /// `(title, default_path)`.
    pub open_directory: fn(AzString, OptionString) -> FilePickerHandle,
    /// `(title, default_path)`: a folder the person grants, answered as the locator `Documents` takes (Android: a persisted tree grant).
    pub open_folder: fn(AzString, OptionString) -> FilePickerHandle,
    /// `(suggested name, MIME type, bytes)`: the system's export dialog; the backend writes the bytes where the person chose and
    /// answers `Selected(name it was saved under)` only after they were written.
    pub export_bytes: fn(AzString, AzString, U8Vec) -> FilePickerHandle,
}

static FILE_PICKER_BACKEND: OnceLock<FilePickerBackend> = OnceLock::new();

/// Install the platform's async file picker.
///
/// The first registration wins;
/// returns `false` when one was already installed (the shells register from
/// a `OnceLock`-guarded site, so that is a programming error, not a race to
/// paper over).
pub fn register_file_picker_backend(backend: FilePickerBackend) -> bool {
    FILE_PICKER_BACKEND.set(backend).is_ok()
}

/// Whether an async backend has been installed (i.e. whether the `*_async`
/// calls will go to the OS picker or answer synchronously / with an error).
#[must_use]
pub fn has_file_picker_backend() -> bool {
    FILE_PICKER_BACKEND.get().is_some()
}

/// The filter patterns of a [`FileTypeList`], in the shape the async
/// backends take: the descriptor is desktop-dialog chrome that neither
/// mobile picker displays.
fn filter_patterns(filter_list: OptionFileTypeList) -> OptionStringVec {
    filter_list.into_option().map(|f| f.document_types).into()
}

/// Convenience shim: show a default "Info" message box.
pub fn msg_box(content: &str) {
    MsgBox::info(AzString::from(content));
}

#[cfg(test)]
#[path = "dialogs_mobile_test.rs"]
mod dialogs_mobile_test;

#[cfg(all(test, not(any(target_os = "android", target_os = "ios"))))]
#[path = "dialogs_export_test.rs"]
mod dialogs_export_test;

#[cfg(test)]
mod autotest_generated {
    use super::*;

    // Every dialog entry point in this file (`MsgBox::ok`, `FileDialog::open_file`,
    // `ColorPickerDialog::open`, `msg_box`, ...) opens a window of the system and
    // waits for a person, so a test never calls one. Instead they are covered by
    // a signature guard (below) that type-checks the FFI surface without running
    // it, and by the android/iOS no-op contract tests, which exercise the branch
    // that genuinely returns without showing a dialog.
    //
    // What IS exercised for real: the three const namespace constructors and the
    // types of the requests. The asking itself is tested in `ask_test.rs`.

    fn s(value: &str) -> AzString {
        AzString::from(value.to_string())
    }

    fn file_type_list(patterns: &[&str], descriptor: &str) -> FileTypeList {
        FileTypeList {
            document_types: StringVec::from_vec(patterns.iter().map(|p| s(p)).collect()),
            document_descriptor: s(descriptor),
        }
    }

    // ---------------------------------------------------------------------
    // Constructors: MsgBox::new / FileDialog::new / ColorPickerDialog::new
    // ---------------------------------------------------------------------

    #[test]
    fn namespace_handles_are_zero_initialised() {
        assert_eq!(MsgBox::new()._reserved, 0);
        assert_eq!(FileDialog::new()._reserved, 0);
        assert_eq!(ColorPickerDialog::new()._reserved, 0);
    }

    #[test]
    fn namespace_handles_are_const_evaluable() {
        // `new()` is `const fn`; if it ever stops being usable in a const context
        // the FFI/api.json static-namespace contract breaks. This fails to compile
        // rather than fails at runtime, which is the point.
        const MSG_BOX: MsgBox = MsgBox::new();
        const FILE_DIALOG: FileDialog = FileDialog::new();
        const COLOR_PICKER: ColorPickerDialog = ColorPickerDialog::new();

        assert_eq!(MSG_BOX._reserved, 0);
        assert_eq!(FILE_DIALOG._reserved, 0);
        assert_eq!(COLOR_PICKER._reserved, 0);
    }

    #[test]
    fn namespace_handles_default_matches_new() {
        assert_eq!(MsgBox::default(), MsgBox::new());
        assert_eq!(FileDialog::default(), FileDialog::new());
        assert_eq!(ColorPickerDialog::default(), ColorPickerDialog::new());
    }

    #[test]
    fn namespace_handles_are_stateless_single_byte_shims() {
        // These types are `#[repr(C)]` placeholders that the FFI layer hangs static
        // methods off. A field creeping in would silently change the C ABI.
        assert_eq!(size_of::<MsgBox>(), 1);
        assert_eq!(size_of::<FileDialog>(), 1);
        assert_eq!(size_of::<ColorPickerDialog>(), 1);
        assert_eq!(align_of::<MsgBox>(), 1);
        assert_eq!(align_of::<FileDialog>(), 1);
        assert_eq!(align_of::<ColorPickerDialog>(), 1);
    }

    #[test]
    fn namespace_handles_are_copy_and_hash_consistently() {
        use std::{
            collections::hash_map::DefaultHasher,
            hash::{Hash, Hasher},
        };

        fn hash_of<T: Hash>(value: &T) -> u64 {
            let mut hasher = DefaultHasher::new();
            value.hash(&mut hasher);
            hasher.finish()
        }

        let original = MsgBox::new();
        let copied = original; // Copy, not a move
        assert_eq!(original, copied);
        assert_eq!(hash_of(&original), hash_of(&copied));
        assert_eq!(hash_of(&MsgBox::new()), hash_of(&MsgBox::new()));
        assert_eq!(hash_of(&FileDialog::new()), hash_of(&FileDialog::new()));
        assert_eq!(
            hash_of(&ColorPickerDialog::new()),
            hash_of(&ColorPickerDialog::new())
        );
    }

    // ---------------------------------------------------------------------
    // FileTypeList / OptionFileTypeList container invariants
    // ---------------------------------------------------------------------

    #[test]
    fn string_vec_round_trips_through_into_library_owned_vec() {
        let original: Vec<AzString> = vec![s("*.png"), s(""), s("*.🎨"), s("a\0b")];
        let round_tripped = StringVec::from_vec(original.clone()).into_library_owned_vec();
        assert_eq!(round_tripped, original);

        // ... and the empty case, which takes the null/zero-length branch.
        let empty = StringVec::from_vec(Vec::<AzString>::new()).into_library_owned_vec();
        assert!(empty.is_empty());
    }

    #[test]
    fn file_type_list_clone_is_equal_and_orders_reflexively() {
        use std::cmp::Ordering;

        let filter = file_type_list(&["*.png", "*.jpg"], "Images");
        let cloned = filter.clone();

        assert_eq!(cloned, filter);
        assert_eq!(filter.partial_cmp(&filter), Some(Ordering::Equal));
        assert_eq!(cloned.document_types.len(), 2);
        assert_eq!(cloned.document_descriptor.as_str(), "Images");
    }

    #[test]
    fn file_type_list_ordering_follows_the_descriptor_when_types_match() {
        use std::cmp::Ordering;

        let a = file_type_list(&["*.png"], "aaa");
        let b = file_type_list(&["*.png"], "bbb");
        assert_eq!(a.partial_cmp(&b), Some(Ordering::Less));
        assert_eq!(b.partial_cmp(&a), Some(Ordering::Greater));
        assert_ne!(a, b);
    }

    #[test]
    fn option_file_type_list_round_trips() {
        let filter = file_type_list(&["*.png"], "Images");

        let some = OptionFileTypeList::Some(filter.clone());
        assert!(some.is_some());
        assert!(!some.is_none());
        assert_eq!(some.as_option(), Some(&filter));
        assert_eq!(some.clone().into_option(), Some(filter));

        let none = OptionFileTypeList::None;
        assert!(none.is_none());
        assert_eq!(none.as_option(), None);
        assert_eq!(OptionFileTypeList::default(), OptionFileTypeList::None);
    }

    // ---------------------------------------------------------------------
    // Modal entry points: signature guard only — calling these would block
    // ---------------------------------------------------------------------

    #[test]
    fn modal_entry_points_keep_their_ffi_signatures() {
        // Coercing to a fn pointer type-checks every exported signature WITHOUT
        // invoking it. api.json / the C bindings are generated from these exact
        // shapes, so an argument reorder or a changed return type must not slip
        // through unnoticed just because no test can safely call them.
        let _ok: fn(AzString, AzString, MsgBoxIcon) = MsgBox::ok;
        let _ok_cancel: fn(AzString, AzString, MsgBoxIcon, OkCancel) -> OkCancel =
            MsgBox::ok_cancel;
        let _yes_no: fn(AzString, AzString, MsgBoxIcon, YesNo) -> YesNo = MsgBox::yes_no;
        let _info: fn(AzString) = MsgBox::info;
        // The pickers are requests: they take the app's context + resume
        // callback and answer through the runtime queue.
        let _color: fn(AzString, OptionColorU, RefAny, ResumeCallback) -> RequestId =
            ColorPickerDialog::open;
        let _open_file: fn(
            AzString,
            OptionString,
            OptionFileTypeList,
            RefAny,
            ResumeCallback,
        ) -> RequestId = FileDialog::open_file;
        let _open_dir: fn(AzString, OptionString, RefAny, ResumeCallback) -> RequestId =
            FileDialog::open_directory;
        let _open_many: fn(
            AzString,
            OptionString,
            OptionFileTypeList,
            RefAny,
            ResumeCallback,
        ) -> RequestId = FileDialog::open_multiple_files;
        let _save_file: fn(AzString, AzString, RefAny, ResumeCallback) -> RequestId =
            FileDialog::save_file;
        let _save_bytes: fn(AzString, AzString, U8Vec) -> bool = FileDialog::save_bytes;
        let _msg_box: fn(&str) = msg_box;
    }

    extern "C" fn resume_noop(
        _: RefAny,
        _: crate::callbacks::CallbackInfo,
        _: RefAny,
    ) -> azul_core::callbacks::Update {
        azul_core::callbacks::Update::DoNothing
    }

    /// Drains the runtime queue and returns the result struct that `request`,
    /// the one request issued by the test, resumed with.
    fn take_result_of(request: RequestId) -> RefAny {
        assert!(request.is_valid(), "the dialog hands out the id of its request");
        let mut completed = crate::request::take_completed();
        assert_eq!(completed.len(), 1, "exactly one completion expected");
        let completed = completed.remove(0);
        assert_eq!(completed.request_id, request, "the result is the one of this dialog");
        completed.result
    }

    // ---------------------------------------------------------------------
    // Async picker handle: the part that never touches a native dialog
    // ---------------------------------------------------------------------

    /// A fresh handle is `Pending`; a backend's `set_status` is what every
    /// clone sees; a pre-answered handle is done on its first poll.
    #[test]
    fn picker_handle_is_shared_between_its_clones_and_answers_once_set() {
        let user_side = FilePickerHandle::new_pending();
        let backend_side = user_side.clone();
        assert_eq!(user_side.poll(), FilePickerStatus::Pending);
        assert!(!user_side.is_done());

        backend_side.set_status(FilePickerStatus::Selected(s("/tmp/a.txt")));
        drop(backend_side); // the backend drops its clone after answering
        assert!(user_side.is_done());
        assert_eq!(
            user_side.poll(),
            FilePickerStatus::Selected(s("/tmp/a.txt"))
        );

        // A flaky delegate that fires twice keeps the LATEST answer.
        user_side.set_status(FilePickerStatus::Cancelled);
        assert_eq!(user_side.poll(), FilePickerStatus::Cancelled);

        let answered = FilePickerHandle::with_status(FilePickerStatus::SelectedMultiple(
            StringVec::from_vec(vec![s("a"), s("b")]),
        ));
        assert!(
            answered.is_done(),
            "a pre-answered handle is done on its first poll"
        );

        // The backend answering AFTER the user dropped their handle must be
        // sound: the clone owns its own strong count. And the null `Default`
        // is an answered Error, never a handle that stays Pending.
        let user = FilePickerHandle::new_pending();
        let backend = user.clone();
        drop(user);
        backend.set_status(FilePickerStatus::Cancelled);
        assert_eq!(backend.poll(), FilePickerStatus::Cancelled);
        drop(backend);

        let null = FilePickerHandle::default();
        assert!(null.ptr.is_null() && !null.run_destructor);
        assert!(matches!(null.poll(), FilePickerStatus::Error(_)));
        assert!(null.is_done());
        assert!(null.clone().ptr.is_null());
        null.set_status(FilePickerStatus::Cancelled); // a no-op, not a crash
    }

    /// Without a registered backend nothing here may block, and the filter
    /// conversion hands the backends exactly the patterns, not the descriptor.
    #[test]
    fn filter_patterns_keep_the_types_and_drop_the_descriptor() {
        let list = file_type_list(&["*.png", "*.jpg"], "Images");
        let patterns = filter_patterns(OptionFileTypeList::Some(list));
        let v = patterns
            .into_option()
            .expect("patterns present")
            .into_library_owned_vec();
        let got: Vec<&str> = v.iter().map(AzString::as_str).collect();
        assert_eq!(got, vec!["*.png", "*.jpg"]);
        assert!(filter_patterns(OptionFileTypeList::None)
            .into_option()
            .is_none());
    }

    // ---------------------------------------------------------------------
    // android / iOS: the no-op branch is the one that CAN be executed safely
    // ---------------------------------------------------------------------

    #[cfg(any(target_os = "android", target_os = "ios"))]
    #[test]
    fn mobile_message_boxes_are_silent_no_ops() {
        MsgBox::ok(s("title"), s("message"), MsgBoxIcon::Error);
        MsgBox::info(s(""));
        msg_box("");
        msg_box("\0\u{1}🎨");
    }

    #[cfg(any(target_os = "android", target_os = "ios"))]
    #[test]
    fn mobile_answer_dialogs_echo_the_default_back() {
        for default in [OkCancel::Ok, OkCancel::Cancel] {
            let answer = MsgBox::ok_cancel(s("t"), s("m"), MsgBoxIcon::Question, default);
            assert_eq!(answer, default);
        }
        for default in [YesNo::Yes, YesNo::No] {
            let answer = MsgBox::yes_no(s("t"), s("m"), MsgBoxIcon::Question, default);
            assert_eq!(answer, default);
        }
    }

    // No native color picker exists on mobile: the request resolves as
    // cancelled through the runtime queue instead of never resolving.
    #[cfg(any(target_os = "android", target_os = "ios"))]
    #[test]
    fn mobile_color_picker_resolves_as_cancelled() {
        let _ = crate::request::take_completed();
        let default = ColorU {
            r: 1,
            g: 2,
            b: 3,
            a: 4,
        };
        let id = ColorPickerDialog::open(
            s("t"),
            OptionColorU::Some(default),
            RefAny::new(()),
            ResumeCallback::create(resume_noop),
        );
        let picked = ColorPickResult::downcast(take_result_of(id))
            .into_option()
            .expect("a ColorPickResult");
        assert!(picked.color.is_none());
    }

    // A mobile build whose shell registered no picker backend resolves every
    // file dialog as a failure that says so (never a cancel: nobody was asked) -
    // never a request that stays open forever.
    #[cfg(any(target_os = "android", target_os = "ios"))]
    #[test]
    fn mobile_file_dialogs_without_a_backend_resolve_as_failures_that_say_so() {
        if has_file_picker_backend() {
            return;
        }
        let _ = crate::request::take_completed();
        let cb = ResumeCallback::create(resume_noop);

        let id = FileDialog::open_file(
            s("t"),
            OptionString::None,
            OptionFileTypeList::None,
            RefAny::new(()),
            cb.clone(),
        );
        let open = FileOpenResult::downcast(take_result_of(id))
            .into_option()
            .expect("a FileOpenResult");
        assert!(open.path.is_none());
        assert!(open.error.as_ref().is_some(), "a failure, not a cancel");

        let id = FileDialog::open_directory(s("t"), OptionString::None, RefAny::new(()), cb.clone());
        let dir = FileOpenResult::downcast(take_result_of(id))
            .into_option()
            .expect("a FileOpenResult");
        assert!(dir.path.is_none());
        assert!(dir.error.as_ref().is_some(), "a failure, not a cancel");

        let id = FileDialog::save_file(s("t"), s("doc.md"), RefAny::new(()), cb.clone());
        let save = SaveTargetResult::downcast(take_result_of(id))
            .into_option()
            .expect("a SaveTargetResult");
        assert!(save.target.is_none());
        assert!(save.error.as_ref().is_some(), "a failure, not a cancel");

        let id = FileDialog::open_multiple_files(
            s("t"),
            OptionString::None,
            OptionFileTypeList::None,
            RefAny::new(()),
            cb,
        );
        let many = FileOpenMultiResult::downcast(take_result_of(id))
            .into_option()
            .expect("a FileOpenMultiResult");
        assert!(many.paths.as_ref().is_empty());
        assert!(many.error.as_ref().is_some(), "a failure, not a cancel");
    }
}

/// `FileDialog` with a registered picker: the request goes to the provider
/// and resumes with what it answers; a provider without a usable
/// answer hands the request to the system's dialog.
#[cfg(all(test, unix, not(any(target_os = "android", target_os = "ios"))))]
mod provider_tests {
    use azul_core::{callbacks::Update, refany::OptionRefAny};

    use super::*;
    use crate::{
        callbacks::CallbackInfo,
        desktop::file_picker::tests::{fake_provider, scratch, with_provider},
    };

    extern "C" fn resumed(_: RefAny, _: CallbackInfo, _: RefAny) -> Update {
        Update::DoNothing
    }

    fn on_result() -> ResumeCallback {
        ResumeCallback {
            cb: resumed,
            ctx: OptionRefAny::None,
        }
    }

    /// The result `id` resumes with, pumping the request queue as the shells
    /// do once per frame.
    fn resumed_with(id: RequestId) -> RefAny {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        loop {
            if let Some(done) = request::take_completed()
                .into_iter()
                .find(|c| c.request_id == id)
            {
                return done.result;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the request did not resume in 20 s"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    const PICKED: &str =
        r#"AZPICK {"v":1,"status":"selected","items":[{"path":"/picked/a.png"},{"path":"/picked/b.png"}]}"#;

    #[test]
    fn open_file_resumes_with_the_path_the_registered_picker_answers() {
        let dir = scratch("open-file");
        let registration = fake_provider(&dir, PICKED, 1);
        let id = with_provider(&registration, || {
            FileDialog::open_file(
                AzString::from("Insert picture"),
                OptionString::None,
                OptionFileTypeList::None,
                RefAny::new(0u8),
                on_result(),
            )
        });
        let result = FileOpenResult::downcast(resumed_with(id)).into_option().expect("an open result");
        assert_eq!(
            result.path.into_option().map(|p| p.as_str().to_string()),
            Some("/picked/a.png".to_string())
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn open_multiple_files_and_save_file_resume_with_the_pickers_answer() {
        let dir = scratch("multi-save");
        let registration = fake_provider(&dir, PICKED, 1);
        let id = with_provider(&registration, || {
            FileDialog::open_multiple_files(
                AzString::from("Attach"),
                OptionString::None,
                OptionFileTypeList::None,
                RefAny::new(0u8),
                on_result(),
            )
        });
        let multi = FileOpenMultiResult::downcast(resumed_with(id))
            .into_option()
            .expect("a multi result");
        let paths: Vec<&str> = multi.paths.as_ref().iter().map(FilePath::as_str).collect();
        assert_eq!(paths, ["/picked/a.png", "/picked/b.png"]);

        let id = with_provider(&registration, || {
            FileDialog::save_file(
                AzString::from("Export"),
                AzString::from("a.png"),
                RefAny::new(0u8),
                on_result(),
            )
        });
        let saved = SaveTargetResult::downcast(resumed_with(id))
            .into_option()
            .expect("a save result");
        let target = saved.target.into_option().expect("a target");
        assert_eq!(target.kind, SaveTargetKind::Path);
        assert_eq!(
            target.path.into_option().map(|p| p.as_str().to_string()),
            Some("/picked/a.png".to_string())
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_cancel_in_the_registered_picker_is_final() {
        let dir = scratch("cancel");
        let registration = fake_provider(
            &dir,
            r#"AZPICK {"v":1,"status":"cancelled"}"#,
            1,
        );
        let id = with_provider(&registration, || {
            FileDialog::open_directory(
                AzString::from("Folder"),
                OptionString::None,
                RefAny::new(0u8),
                on_result(),
            )
        });
        let result = FileOpenResult::downcast(resumed_with(id)).into_option().expect("a result");
        assert!(result.path.into_option().is_none());
        let _ = std::fs::remove_dir_all(dir);
    }
}
