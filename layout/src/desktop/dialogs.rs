//! Native OS dialog wrappers (message boxes, file open/save, color picker).
//!
//! Desktop targets back this with the `tfd` (tiny-file-dialogs) crate; on
//! Android / iOS every method is a no-op that returns the "cancelled / safe
//! default" answer (there is no equivalent of `tfd` on those platforms from
//! a pure-Rust crate, and `tfd 0.1.0` does not cross-compile for them
//! anyway). The public type surface is identical on every target so
//! consumer code keeps compiling.

use azul_core::{refany::RefAny, task::RequestId};
use azul_css::{
    corety::OptionString,
    impl_option,
    props::basic::color::{ColorU, OptionColorU},
    AzString, OptionStringVec, StringVec, U8Vec,
};
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use tfd::{DefaultColorValue, MessageBoxIcon};

#[cfg(not(any(target_os = "android", target_os = "ios")))]
use super::file_picker::{self, PickAnswer, PickOp, PickRequest};
use crate::{
    callbacks::ResumeCallback,
    file::{FilePath, FilePathVec, OptionFilePath},
    request,
};

/// Static-method namespace for `tfd`-backed message-box dialogs.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
#[repr(C)]
#[allow(clippy::pub_underscore_fields)] // _reserved: FFI/api.json static-namespace placeholder
                                        // field
pub struct MsgBox {
    /// Placeholder byte reserved for C ABI struct compatibility (zero in normal use).
    pub _reserved: u8,
}

/// Static-method namespace for `tfd`-backed file dialogs.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
#[repr(C)]
#[allow(clippy::pub_underscore_fields)] // _reserved: FFI/api.json static-namespace placeholder
                                        // field
pub struct FileDialog {
    /// Placeholder byte reserved for C ABI struct compatibility (zero in normal use).
    pub _reserved: u8,
}

/// Static-method namespace for the `tfd`-backed color picker dialog.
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

#[cfg(not(any(target_os = "android", target_os = "ios")))]
impl From<tfd::OkCancel> for OkCancel {
    #[inline]
    fn from(e: tfd::OkCancel) -> Self {
        match e {
            tfd::OkCancel::Ok => Self::Ok,
            tfd::OkCancel::Cancel => Self::Cancel,
        }
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
impl From<OkCancel> for tfd::OkCancel {
    #[inline]
    fn from(e: OkCancel) -> Self {
        match e {
            OkCancel::Ok => Self::Ok,
            OkCancel::Cancel => Self::Cancel,
        }
    }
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

#[cfg(not(any(target_os = "android", target_os = "ios")))]
impl From<YesNo> for tfd::YesNo {
    #[inline]
    fn from(e: YesNo) -> Self {
        match e {
            YesNo::Yes => Self::Yes,
            YesNo::No => Self::No,
        }
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
impl From<tfd::YesNo> for YesNo {
    #[inline]
    fn from(e: tfd::YesNo) -> Self {
        match e {
            tfd::YesNo::Yes => Self::Yes,
            tfd::YesNo::No => Self::No,
        }
    }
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

#[cfg(not(any(target_os = "android", target_os = "ios")))]
impl From<MsgBoxIcon> for MessageBoxIcon {
    #[inline]
    fn from(e: MsgBoxIcon) -> Self {
        match e {
            MsgBoxIcon::Info => Self::Info,
            MsgBoxIcon::Warning => Self::Warning,
            MsgBoxIcon::Error => Self::Error,
            MsgBoxIcon::Question => Self::Question,
        }
    }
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

    /// "Ok" message box - title, message, icon. Quotes are stripped from the
    /// message to work around `tfd` misinterpreting them as shell metacharacters
    /// on some platforms.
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
            let mut msg = message.as_str().to_string();
            msg = msg.replace('\"', "");
            msg = msg.replace('\'', "");
            tfd::MessageBox::new(title.as_str(), &msg)
                .with_icon(icon.into())
                .run_modal();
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
            tfd::MessageBox::new(title.as_str(), message.as_str())
                .with_icon(icon.into())
                .run_modal_ok_cancel(default.into())
                .into()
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
            tfd::MessageBox::new(title.as_str(), message.as_str())
                .with_icon(icon.into())
                .run_modal_yes_no(default.into())
                .into()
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

    /// Opens the system color picker and invokes `on_result` with a `ColorPickResult` (`color` is `None` if cancelled).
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
                    ColorPickResult {
                        color: color.into(),
                    },
                );
            }
            request::mock::Answer::Unmocked => {
                return request::complete(
                    data,
                    on_result,
                    ColorPickResult {
                        color: OptionColorU::None,
                    },
                );
            }
        }
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        let color = {
            let rgb = default_value
                .into_option()
                .map_or([0, 0, 0], |c| [c.r, c.g, c.b]);
            let default_color = DefaultColorValue::RGB(rgb);
            let result = tfd::ColorChooser::new(title.as_str())
                .with_default_color(default_color)
                .run_modal();
            match result {
                Some(r) => OptionColorU::Some(ColorU {
                    r: r.1[0],
                    g: r.1[1],
                    b: r.1[2],
                    a: ColorU::ALPHA_OPAQUE,
                }),
                None => OptionColorU::None,
            }
        };
        // No native color picker exists on mobile; the request resolves as
        // cancelled rather than never resolving.
        #[cfg(any(target_os = "android", target_os = "ios"))]
        let color = {
            let _ = (title, default_value);
            OptionColorU::None
        };
        request::complete(data, on_result, ColorPickResult { color })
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

/// The desktop's "save as": the dialog and the write. A cancel and a write that failed are two answers.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn desktop_export(suggested_name: &str, bytes: &[u8]) -> ExportResult {
    let mut dialog = tfd::FileDialog::new("Save");
    if !suggested_name.is_empty() {
        dialog = dialog.with_path(suggested_name);
    }
    match dialog.save_file() {
        Some(path) => written_export(&path, bytes),
        None => ExportResult::new(OptionString::None),
    }
}

/// Writes the export to the `path` the person chose: the name it has there, or why it is not there.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn written_export(path: &str, bytes: &[u8]) -> ExportResult {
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

/// The folder a desktop dialog answered, as a [`FolderPickResult`] (on a desktop a path is the locator).
#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn folder_of(opened: FileOpenResult) -> FolderPickResult {
    FolderPickResult {
        locator: opened.path.into_option().map(|p| AzString::from(p.as_str())).into(),
        error: opened.error,
    }
}

/// Result of `ColorPickerDialog::open`. `color` is `None` if cancelled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(C)]
pub struct ColorPickResult {
    /// Selected RGBA color, or `None` if the user cancelled the color picker.
    pub color: OptionColorU,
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
        result.downcast_ref::<Self>().map(|r| *r).into()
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

/// Apply a [`FileTypeList`] filter to a `tfd::FileDialog`.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
// consumes the FileTypeList forwarded from the by-value FFI file-dialog API.
#[allow(clippy::needless_pass_by_value)]
fn apply_filter(mut dialog: tfd::FileDialog, filter: FileTypeList) -> tfd::FileDialog {
    let v = filter.document_types.clone().into_library_owned_vec();
    let patterns: Vec<&str> = v.iter().map(AzString::as_str).collect();
    dialog = dialog.with_filter(&patterns, filter.document_descriptor.as_str());
    dialog
}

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

/// What a provider's answer resumes a request with: the picked paths, the
/// cancelled result, or - when the provider had no usable answer - what the
/// system's dialog (`native`) answers for the same request.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn provider_answer<T>(
    answer: PickAnswer,
    picked: impl FnOnce(Vec<String>) -> T,
    cancelled: T,
    native: impl FnOnce() -> T,
) -> T {
    match answer {
        PickAnswer::Selected(paths) => picked(paths),
        PickAnswer::Cancelled => cancelled,
        PickAnswer::Error(why) | PickAnswer::Unusable(why) => {
            eprintln!("[azul][file-picker] {why}: the system's dialog answers");
            native()
        }
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn file_path(path: String) -> FilePath {
    FilePath::new(AzString::from(path))
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn path_target(path: String) -> SaveTarget {
    SaveTarget {
        kind: SaveTargetKind::Path,
        path: OptionFilePath::Some(file_path(path)),
        handle_id: 0,
    }
}

/// A `tfd` dialog titled, placed and filtered as `pick` asks.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn tfd_dialog(pick: &PickRequest) -> tfd::FileDialog {
    let mut dialog = tfd::FileDialog::new(&pick.title);
    if let Some(location) = &pick.default_location {
        dialog = dialog.with_path(location);
    }
    if let Some((descriptor, patterns)) = pick.filters.first() {
        let filter = FileTypeList {
            document_types: StringVec::from_vec(
                patterns.iter().map(|p| AzString::from(p.as_str())).collect(),
            ),
            document_descriptor: AzString::from(descriptor.as_str()),
        };
        dialog = apply_filter(dialog, filter);
    }
    dialog
}

/// The system's answer to an open request: under an e2e run the mock store's
/// (or cancelled, loudly - a real dialog would hang the test), else tfd's.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn desktop_open_file(pick: &PickRequest) -> FileOpenResult {
    match request::mock::take_file_open("FileDialog::open_file") {
        request::mock::Answer::Mocked(path) => FileOpenResult::new(path.map(FilePath::new).into()),
        request::mock::Answer::Unmocked => FileOpenResult::new(OptionFilePath::None),
        request::mock::Answer::NotArmed => {
            FileOpenResult::new(tfd_dialog(pick).open_file().map(file_path).into())
        }
    }
}

/// [`desktop_open_file`] for a folder. macOS: our own script, not tfd's (its
/// two-step conversion fails on every pick: see `macos_folder_script`).
#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn desktop_open_directory(pick: &PickRequest) -> FileOpenResult {
    match request::mock::take_file_open("FileDialog::open_directory") {
        request::mock::Answer::Mocked(path) => FileOpenResult::new(path.map(FilePath::new).into()),
        request::mock::Answer::Unmocked => FileOpenResult::new(OptionFilePath::None),
        request::mock::Answer::NotArmed => {
            #[cfg(target_os = "macos")]
            let picked = macos_choose_folder(&pick.title, pick.default_location.as_deref());
            #[cfg(not(target_os = "macos"))]
            let picked = tfd_dialog(pick).select_folder();
            FileOpenResult::new(picked.map(file_path).into())
        }
    }
}

/// [`desktop_open_file`] for several files.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn desktop_open_multiple_files(pick: &PickRequest) -> FileOpenMultiResult {
    let paths = match request::mock::take_file_open_multi() {
        request::mock::Answer::Mocked(paths) => paths.into_iter().map(FilePath::new).collect(),
        request::mock::Answer::Unmocked => Vec::new(),
        request::mock::Answer::NotArmed => tfd_dialog(pick)
            .with_multiple_selection(true)
            .open_files()
            .unwrap_or_default()
            .into_iter()
            .map(file_path)
            .collect(),
    };
    FileOpenMultiResult::new(FilePathVec::from_vec(paths))
}

/// [`desktop_open_file`] for where to save: `pick.default_location` is the
/// suggested file name.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn desktop_save_file(pick: &PickRequest) -> SaveTargetResult {
    let target = match request::mock::take_save_file() {
        request::mock::Answer::Mocked(path) => path.map(|p| path_target(p.as_str().to_string())),
        request::mock::Answer::Unmocked => None,
        request::mock::Answer::NotArmed => tfd_dialog(pick).save_file().map(path_target),
    };
    SaveTargetResult::new(target.into())
}

/// The `AppleScript` of the macOS folder picker: `choose folder`, its answer
/// turned into a POSIX path IN THE SAME SCRIPT (a folder's ends in `/`).
///
/// tfd 0.1.2 runs `choose folder` alone and feeds its output to a second
/// `osascript`: `POSIX path of alias Macintosh HD:Users:me:` - the alias
/// unquoted, an `AppleScript` syntax error (-2740) - so every folder the user
/// picked came back as "cancelled" (`AzCode`: "selecting a folder does
/// nothing").
#[cfg(any(target_os = "macos", test))]
pub(crate) fn macos_folder_script(title: &str, default_path: Option<&str>) -> String {
    use core::fmt::Write as _;
    let mut script = format!(
        "POSIX path of (choose folder with prompt \"{}\"",
        applescript_text(title)
    );
    if let Some(path) = default_path.filter(|p| !p.is_empty()) {
        let _ = write!(
            script,
            " default location (POSIX file \"{}\")",
            applescript_text(path)
        );
    }
    script.push(')');
    script
}

/// `text` as the inside of an `AppleScript` string literal: the backslashes
/// escaped first, then the quotes (tfd's order doubled the backslash of an
/// escaped quote).
#[cfg(any(target_os = "macos", test))]
fn applescript_text(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

/// The macOS folder picker: `osascript` running [`macos_folder_script`].
/// `None` when the user cancelled (osascript fails with -128) or the picker
/// could not run.
#[cfg(target_os = "macos")]
fn macos_choose_folder(title: &str, default_path: Option<&str>) -> Option<String> {
    let output = std::process::Command::new("osascript")
        .arg("-e")
        .arg(macos_folder_script(title, default_path))
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let path = String::from_utf8_lossy(&output.stdout)
        .trim_end_matches(['\n', '\r'])
        .to_string();
    (!path.is_empty()).then_some(path)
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
            match file_picker::ask_preferred(&pick) {
                Some(pending) => request::defer(
                    data,
                    on_result,
                    Box::new(move || {
                        let answer = pending.poll()?;
                        Some(RefAny::new(provider_answer(
                            answer,
                            |paths| {
                                FileOpenResult::new(paths.into_iter().next().map(file_path).into())
                            },
                            FileOpenResult::new(OptionFilePath::None),
                            || desktop_open_file(&pick),
                        )))
                    }),
                ),
                None => request::complete(data, on_result, desktop_open_file(&pick)),
            }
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
            match file_picker::ask_preferred(&pick) {
                Some(pending) => request::defer(
                    data,
                    on_result,
                    Box::new(move || {
                        let answer = pending.poll()?;
                        Some(RefAny::new(provider_answer(
                            answer,
                            |paths| {
                                FileOpenResult::new(paths.into_iter().next().map(file_path).into())
                            },
                            FileOpenResult::new(OptionFilePath::None),
                            || desktop_open_directory(&pick),
                        )))
                    }),
                ),
                None => request::complete(data, on_result, desktop_open_directory(&pick)),
            }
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
            match file_picker::ask_preferred(&pick) {
                Some(pending) => request::defer(
                    data,
                    on_result,
                    Box::new(move || {
                        let answer = pending.poll()?;
                        Some(RefAny::new(folder_of(provider_answer(
                            answer,
                            |paths| FileOpenResult::new(paths.into_iter().next().map(file_path).into()),
                            FileOpenResult::new(OptionFilePath::None),
                            || desktop_open_directory(&pick),
                        ))))
                    }),
                ),
                None => request::complete(data, on_result, folder_of(desktop_open_directory(&pick))),
            }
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
            // the desktop's dialog is modal and answers here, like the other desktop requests
            request::complete(data, on_result, desktop_export(suggested_name.as_str(), bytes.as_ref()))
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
            match file_picker::ask_preferred(&pick) {
                Some(pending) => request::defer(
                    data,
                    on_result,
                    Box::new(move || {
                        let answer = pending.poll()?;
                        Some(RefAny::new(provider_answer(
                            answer,
                            |paths| {
                                FileOpenMultiResult::new(FilePathVec::from_vec(
                                    paths.into_iter().map(file_path).collect(),
                                ))
                            },
                            FileOpenMultiResult::new(FilePathVec::from_vec(Vec::new())),
                            || desktop_open_multiple_files(&pick),
                        )))
                    }),
                ),
                None => request::complete(data, on_result, desktop_open_multiple_files(&pick)),
            }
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
            match file_picker::ask_preferred(&pick) {
                Some(pending) => request::defer(
                    data,
                    on_result,
                    Box::new(move || {
                        let answer = pending.poll()?;
                        Some(RefAny::new(provider_answer(
                            answer,
                            |paths| {
                                SaveTargetResult::new(paths.into_iter().next().map(path_target).into())
                            },
                            SaveTargetResult::new(OptionSaveTarget::None),
                            || desktop_save_file(&pick),
                        )))
                    }),
                ),
                None => request::complete(data, on_result, desktop_save_file(&pick)),
            }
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

    /// Prompts the user to save `bytes` under `suggested_name` with MIME type `mime` (triggers a browser download on web). Returns `false` if cancelled or failed.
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
    /// `true` if `save_bytes` succeeded or matched, or `false` otherwise.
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
            let mut dialog = tfd::FileDialog::new("Save");
            if !suggested_name.as_str().is_empty() {
                dialog = dialog.with_path(suggested_name.as_str());
            }
            match dialog.save_file() {
                Some(path) => crate::file::file_write(&path, bytes.as_ref()).is_ok(),
                None => false,
            }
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
// `FileDialog::open_file` above BLOCKS until the user answers. That is fine
// on the desktop (tfd runs a nested modal loop) and fatal on mobile: the iOS
// document picker is sheet-modal and reports through a delegate on the main
// thread, Android's is an `Intent` whose result arrives at
// `onActivityResult` — blocking the UI thread waiting for either deadlocks
// the app. So the mobile shape is a HANDLE the caller polls from its normal
// callbacks, and the desktop answers the same handle synchronously so one
// application code path works everywhere.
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

    /// A handle that is ALREADY answered — what the desktop returns after its
    /// synchronous dialog, and what a platform with no picker returns with an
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

/// The OS file-picker plumbing a platform shell installs at startup — the
/// async equivalent of the `tfd` calls above.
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
mod macos_folder_picker_tests {
    use super::macos_folder_script;

    /// AzCode, 2026-10-07: "selecting a folder does absolutely nothing". tfd
    /// 0.1.2 ran `choose folder` alone and fed its output to a SECOND
    /// osascript, `POSIX path of alias Macintosh HD:Users:...:` - unquoted,
    /// an AppleScript syntax error - so every folder picked on macOS came
    /// back as "cancelled". The picked folder has to come back as a POSIX
    /// path from the same script.
    #[test]
    fn the_macos_folder_picker_asks_for_the_posix_path_in_the_same_script() {
        assert_eq!(
            macos_folder_script("Open a folder", None),
            "POSIX path of (choose folder with prompt \"Open a folder\")"
        );
        assert_eq!(
            macos_folder_script("Say \"hi\" \\o/", Some("/Users/me/My \"Code\"")),
            "POSIX path of (choose folder with prompt \"Say \\\"hi\\\" \\\\o/\" default location \
             (POSIX file \"/Users/me/My \\\"Code\\\"\"))"
        );
        assert_eq!(
            macos_folder_script("Open a folder", Some("")),
            "POSIX path of (choose folder with prompt \"Open a folder\")",
            "an empty default path is no default location"
        );
    }

    /// The script is AppleScript macOS can compile (`osacompile` parses
    /// without running it: no dialog opens). tfd's second step did not:
    /// `osacompile -e 'POSIX path of alias Macintosh HD:Users:me:'` fails
    /// with -2740.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_macos_folder_picker_script_is_valid_applescript() {
        let out = std::env::temp_dir().join(format!(
            "azul-folder-picker-{}.scpt",
            std::process::id()
        ));
        for script in [
            macos_folder_script("Open a folder", None),
            macos_folder_script("Open \"a\" folder \\ here", Some("/tmp")),
        ] {
            let status = std::process::Command::new("osacompile")
                .arg("-e")
                .arg(&script)
                .arg("-o")
                .arg(&out)
                .status()
                .expect("osacompile runs");
            assert!(status.success(), "{script}");
        }
        let _ = std::fs::remove_file(&out);
    }
}

#[cfg(test)]
mod autotest_generated {
    use super::*;

    // Every dialog entry point in this file (`MsgBox::ok`, `FileDialog::open_file`,
    // `ColorPickerDialog::open`, `msg_box`, ...) ends in a `run_modal()` /
    // `open_file()` call that blocks on a native modal window. Calling one from a
    // test would hang the test binary forever (or shell out to zenity/kdialog on
    // a headless box), so they are NEVER invoked here. Instead they are covered by
    // a signature guard (below) that type-checks the FFI surface without running
    // it, and by the android/iOS no-op contract tests, which exercise the branch
    // that genuinely returns without showing a dialog.
    //
    // What IS exercised for real: the three const namespace constructors, the
    // `tfd` enum conversions, and `apply_filter` — a pure builder that never
    // opens anything.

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
    // Enum conversions to/from `tfd` (round-trip: encode == decode)
    // ---------------------------------------------------------------------

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    #[test]
    fn ok_cancel_round_trips_through_tfd() {
        for variant in [OkCancel::Ok, OkCancel::Cancel] {
            let encoded: tfd::OkCancel = variant.into();
            let decoded: OkCancel = encoded.into();
            assert_eq!(decoded, variant, "round-trip lost {variant:?}");
        }

        // ... and the other direction, exhaustively.
        assert_eq!(OkCancel::from(tfd::OkCancel::Ok), OkCancel::Ok);
        assert_eq!(OkCancel::from(tfd::OkCancel::Cancel), OkCancel::Cancel);
    }

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    #[test]
    fn yes_no_round_trips_through_tfd() {
        for variant in [YesNo::Yes, YesNo::No] {
            let encoded: tfd::YesNo = variant.into();
            let decoded: YesNo = encoded.into();
            assert_eq!(decoded, variant, "round-trip lost {variant:?}");
        }

        assert_eq!(YesNo::from(tfd::YesNo::Yes), YesNo::Yes);
        assert_eq!(YesNo::from(tfd::YesNo::No), YesNo::No);
    }

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    #[test]
    fn answer_enums_must_be_converted_by_variant_never_by_discriminant() {
        // azul declares `OkCancel { Ok, Cancel }` (Ok = 0) but tfd declares
        // `OkCancel { Cancel = 0, Ok = 1 }` — the discriminants are INVERTED.
        // Same story for YesNo. So a `transmute` or an `as`-cast in place of the
        // `From` impls would silently turn "Ok" into "Cancel", i.e. hand the caller
        // the exact opposite of what the user clicked. This test pins the mismatch
        // so nobody "optimises" the match arms into a cast.
        assert_eq!(OkCancel::Ok as u8, 0);
        assert_eq!(OkCancel::Cancel as u8, 1);
        assert_eq!(tfd::OkCancel::Ok as u8, 1);
        assert_eq!(tfd::OkCancel::Cancel as u8, 0);

        assert_eq!(YesNo::Yes as u8, 0);
        assert_eq!(YesNo::No as u8, 1);
        assert_eq!(tfd::YesNo::Yes as u8, 1);
        assert_eq!(tfd::YesNo::No as u8, 0);

        // The conversions must follow the variant, not the number.
        assert_eq!(tfd::OkCancel::from(OkCancel::Ok), tfd::OkCancel::Ok);
        assert_eq!(tfd::YesNo::from(YesNo::Yes), tfd::YesNo::Yes);
    }

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    #[test]
    fn msg_box_icon_maps_to_the_matching_tfd_icon() {
        let mapping = [
            (MsgBoxIcon::Info, MessageBoxIcon::Info),
            (MsgBoxIcon::Warning, MessageBoxIcon::Warning),
            (MsgBoxIcon::Error, MessageBoxIcon::Error),
            (MsgBoxIcon::Question, MessageBoxIcon::Question),
        ];
        for (ours, theirs) in mapping {
            assert_eq!(
                MessageBoxIcon::from(ours),
                theirs,
                "wrong icon for {ours:?}"
            );
        }

        // Injective: four distinct inputs must not collapse onto three icons.
        let encoded: Vec<MessageBoxIcon> = mapping
            .iter()
            .map(|(ours, _)| MessageBoxIcon::from(*ours))
            .collect();
        for (i, a) in encoded.iter().enumerate() {
            for b in encoded.iter().skip(i + 1) {
                assert_ne!(a, b, "two MsgBoxIcon variants map to the same tfd icon");
            }
        }
    }

    // ---------------------------------------------------------------------
    // apply_filter — the only non-modal logic in this file
    // ---------------------------------------------------------------------

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    #[test]
    fn apply_filter_with_no_patterns_does_not_panic() {
        let dialog = apply_filter(tfd::FileDialog::new("title"), file_type_list(&[], ""));
        assert!(dialog.filter_patterns().is_empty());
        assert_eq!(dialog.filter_description(), "");
    }

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    #[test]
    fn apply_filter_with_a_default_constructed_string_vec_does_not_panic() {
        // `StringVec::new()` is the empty/possibly-null-pointer case that
        // `into_library_owned_vec` has to survive.
        let filter = FileTypeList {
            document_types: StringVec::new(),
            document_descriptor: s("no types"),
        };
        let dialog = apply_filter(tfd::FileDialog::new("title"), filter);
        assert!(dialog.filter_patterns().is_empty());
        assert_eq!(dialog.filter_description(), "no types");
    }

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    #[test]
    fn apply_filter_preserves_patterns_verbatim_and_in_order() {
        let filter = file_type_list(&["*.png", "*.jpg", "*.png", ""], "Images");
        let dialog = apply_filter(tfd::FileDialog::new("title"), filter);

        // Duplicates and the empty pattern survive: the filter is a pass-through,
        // not a set.
        assert_eq!(dialog.filter_patterns(), &["*.png", "*.jpg", "*.png", ""]);
        assert_eq!(dialog.filter_description(), "Images");
    }

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    #[test]
    fn apply_filter_preserves_unicode_patterns() {
        let patterns = [
            "*.图片",         // CJK
            "*.🎨",           // astral-plane emoji
            "*.مِلَف",          // RTL with combining marks
            "*.e\u{0301}xt",  // decomposed é — must not be normalised away
            "*.\u{200B}zwsp", // zero-width space
        ];
        let filter = file_type_list(&patterns, "Ünïcödé — файлы 🎨");
        let dialog = apply_filter(tfd::FileDialog::new("title"), filter);

        assert_eq!(dialog.filter_patterns(), &patterns);
        assert_eq!(dialog.filter_description(), "Ünïcödé — файлы 🎨");
    }

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    #[test]
    fn apply_filter_does_not_truncate_at_interior_nul_bytes() {
        // A NUL is a legal Rust `str` byte but terminates a C string. `apply_filter`
        // is pure Rust, so it must hand the bytes on intact rather than silently
        // cutting the pattern short (a truncation here would turn "*.png\0evil" into
        // a filter the caller never asked for).
        let filter = file_type_list(&["*.pn\0g", "\0", "a\u{1}b\u{7f}"], "desc\0ription");
        let dialog = apply_filter(tfd::FileDialog::new("title"), filter);

        assert_eq!(
            dialog.filter_patterns(),
            &["*.pn\0g", "\0", "a\u{1}b\u{7f}"]
        );
        assert_eq!(dialog.filter_description(), "desc\0ription");
        assert_eq!(dialog.filter_patterns()[0].len(), 6); // bytes kept, not cut at the NUL
    }

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    #[test]
    fn apply_filter_passes_shell_metacharacters_through_unchanged() {
        // Documents the ACTUAL behaviour: unlike `MsgBox::ok` (which strips quotes
        // before handing the string to tfd), `apply_filter` sanitises nothing. If a
        // sanitisation step is ever added, this test should be updated deliberately
        // — it must not change by accident.
        let hostile = ["\"", "'", "$(id)", "`id`", "a;b", "x\ny", "--", "*"];
        let filter = file_type_list(&hostile, "\"quoted\" $(id)");
        let dialog = apply_filter(tfd::FileDialog::new("title"), filter);

        assert_eq!(dialog.filter_patterns(), &hostile);
        assert_eq!(dialog.filter_description(), "\"quoted\" $(id)");
    }

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    #[test]
    fn apply_filter_survives_a_huge_filter_list() {
        let patterns: Vec<String> = (0..2000).map(|i| format!("*.ext{i}")).collect();
        let descriptor = "d".repeat(64 * 1024);
        let filter = FileTypeList {
            document_types: StringVec::from_vec(
                patterns.iter().map(|p| s(p)).collect::<Vec<AzString>>(),
            ),
            document_descriptor: s(&descriptor),
        };

        let dialog = apply_filter(tfd::FileDialog::new("title"), filter);

        assert_eq!(dialog.filter_patterns().len(), 2000);
        assert_eq!(dialog.filter_patterns()[0], "*.ext0");
        assert_eq!(dialog.filter_patterns()[1999], "*.ext1999");
        assert_eq!(dialog.filter_description().len(), 64 * 1024);
    }

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    #[test]
    fn apply_filter_overwrites_rather_than_appends() {
        // tfd's `with_filter` assigns, so applying twice is last-write-wins. Worth
        // pinning: an `open_file` caller that expects the two lists to merge would
        // silently lose the first set of extensions.
        let dialog = tfd::FileDialog::new("title");
        let dialog = apply_filter(dialog, file_type_list(&["*.png"], "Images"));
        let dialog = apply_filter(dialog, file_type_list(&["*.txt"], "Text"));

        assert_eq!(dialog.filter_patterns(), &["*.txt"]);
        assert_eq!(dialog.filter_description(), "Text");
    }

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    #[test]
    fn apply_filter_leaves_the_rest_of_the_dialog_alone() {
        // `open_multiple_files` sets the path + multi-select BEFORE calling
        // apply_filter; the filter must not clobber either.
        let dialog = tfd::FileDialog::new("title")
            .with_path("/tmp/somewhere")
            .with_multiple_selection(true);
        let dialog = apply_filter(dialog, file_type_list(&["*.png"], "Images"));

        assert_eq!(dialog.path(), "/tmp/somewhere");
        assert!(dialog.multiple_selection());
        assert_eq!(dialog.filter_patterns(), &["*.png"]);
    }

    // ---------------------------------------------------------------------
    // FileTypeList / OptionFileTypeList container invariants
    // ---------------------------------------------------------------------

    #[test]
    fn string_vec_round_trips_through_into_library_owned_vec() {
        // This is the exact conversion `apply_filter` performs internally.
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

/// `FileDialog` with a registered picker: the request goes to the provider,
/// on a worker, and resumes with what it answers; a provider without a usable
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
    /// do once per frame (a provider is a real process).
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
        r#"echo 'AZPICK {"v":1,"status":"selected","items":[{"path":"/picked/a.png"},{"path":"/picked/b.png"}]}'"#;

    #[test]
    fn open_file_resumes_with_the_path_the_registered_picker_answers() {
        let dir = scratch("open-file");
        let registration = fake_provider(&dir, &format!("read line; {PICKED}"), 1);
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
        let registration = fake_provider(&dir, &format!("read line; {PICKED}"), 1);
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
            r#"read line; echo 'AZPICK {"v":1,"status":"cancelled"}'"#,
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

    #[test]
    fn a_provider_without_a_usable_answer_hands_the_request_to_the_system_dialog() {
        let mut asked = false;
        let result = provider_answer(
            file_picker::PickAnswer::Unusable("ended without an answer".to_string()),
            |_| "picked",
            "cancelled",
            || {
                asked = true;
                "the system's dialog"
            },
        );
        assert!(asked);
        assert_eq!(result, "the system's dialog");
        let mut asked = false;
        let error = provider_answer(
            file_picker::PickAnswer::Error("no keys".to_string()),
            |_| "picked",
            "cancelled",
            || {
                asked = true;
                "the system's dialog"
            },
        );
        assert!(asked, "the path-only API cannot carry the error: the system's dialog answers");
        assert_eq!(error, "the system's dialog");
        let cancelled = provider_answer(
            file_picker::PickAnswer::Cancelled,
            |_| "picked",
            "cancelled",
            || "the system's dialog",
        );
        assert_eq!(cancelled, "cancelled");
    }
}
