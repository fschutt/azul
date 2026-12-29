//! The dialogs of Windows: `IFileOpenDialog`, `IFileSaveDialog`, `ChooseColorW` and `MessageBoxW`.
//!
//! Each returns only when the person has answered, so each has a thread of its own. The window that asked is the owner of a file or
//! colour dialog: it takes no input while the dialog is open, it stays behind it, and it goes on painting.
//!
//! Functions that an edition of Windows may lack are looked up when they are needed. A missing one is answered with
//! [`DialogAnswer::NoDialog`] and its name.

use core::ffi::c_void;

use azul_layout::desktop::{
    dialogs::MsgBoxIcon,
    file_picker::{PickOp, PickRequest},
    message_box::{Buttons, Message},
    native_dialog::{self, ColorRequest, DialogAnswer, PendingDialog},
};
use windows::{
    core::{Interface, GUID, HRESULT, HSTRING, PCWSTR, PWSTR},
    Win32::{
        Foundation::{COLORREF, HWND},
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
            COINIT_DISABLE_OLE1DDE,
        },
        UI::{
            Controls::Dialogs::{CC_FULLOPEN, CC_RGBINIT, CHOOSECOLORW},
            Shell::{
                Common::COMDLG_FILTERSPEC, FileOpenDialog, FileSaveDialog, IFileDialog, IFileOpenDialog, IFileSaveDialog,
                IShellItem, FILEOPENDIALOGOPTIONS, FOS_ALLOWMULTISELECT, FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR,
                FOS_OVERWRITEPROMPT, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
            },
        },
    },
};

use crate::desktop::shell2::{common::dlopen::DynamicLibrary as _, windows::dlopen::DynamicLibrary};

/// `HRESULT_FROM_WIN32(ERROR_CANCELLED)`: the person closed the dialog.
const CANCELLED: HRESULT = HRESULT(0x8007_04C7_u32.cast_signed());
/// The class is not on this computer. Example: Windows Server Core, which has no shell.
const NOT_REGISTERED: HRESULT = HRESULT(0x8004_0154_u32.cast_signed());

/// Shows a path as an item of the shell.
type CreateItem = unsafe extern "system" fn(PCWSTR, *mut c_void, *const GUID, *mut *mut c_void) -> HRESULT;
type ChooseColor = unsafe extern "system" fn(*mut CHOOSECOLORW) -> i32;
type LastDialogError = unsafe extern "system" fn() -> u32;
type MessageBox = unsafe extern "system" fn(*mut c_void, *const u16, *const u16, u32) -> i32;

fn library(name: &str) -> Result<DynamicLibrary, String> {
    DynamicLibrary::load(name).map_err(|_| format!("This edition of Windows has no \u{201c}{name}\u{201d}."))
}

/// The function `name` of `library`. `T` is the type of its pointer.
fn function<T>(library: &DynamicLibrary, name: &str) -> Result<T, String> {
    // SAFETY: the callers name the type that the header of Windows gives this function.
    unsafe { library.get_symbol::<T>(name) }.map_err(|_| format!("This edition of Windows has no \u{201c}{name}\u{201d}."))
}

/// Runs `show` on a thread of its own, with COM ready.
fn on_a_thread<T: Send + 'static>(owner: isize, show: impl FnOnce(HWND) -> DialogAnswer<T> + Send + 'static) -> PendingDialog<T> {
    let (reply, pending) = native_dialog::pending();
    let started = std::thread::Builder::new().name("azul-dialog".to_string()).spawn(move || {
        // SAFETY: a new thread that has not chosen an apartment; paired with `CoUninitialize` below.
        let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        reply.give(show(HWND(owner as *mut c_void)));
        if com.is_ok() {
            // SAFETY: pairs the successful `CoInitializeEx` above; `show` has released its objects.
            unsafe { CoUninitialize() };
        }
    });
    match started {
        Ok(_thread) => pending,
        Err(why) => PendingDialog::answered(DialogAnswer::Failed(format!("The dialog could not open: {why}"))),
    }
}

/// Opens the dialog for `request`. `owner` is the window that asked, 0 for none.
pub fn pick(request: PickRequest, owner: isize) -> PendingDialog<Vec<String>> {
    on_a_thread(owner, move |owner| {
        // SAFETY: COM is ready on this thread, and every interface is used and released here.
        match unsafe { show(&request, owner) } {
            Ok(paths) if paths.is_empty() => {
                DialogAnswer::Failed("The dialog gave a place that is no file on this computer.".to_string())
            }
            Ok(paths) => DialogAnswer::Chosen(paths),
            Err(why) if why.code() == CANCELLED => DialogAnswer::Cancelled,
            Err(why) if why.code() == NOT_REGISTERED => {
                DialogAnswer::NoDialog("This edition of Windows has no file dialog.".to_string())
            }
            Err(why) => DialogAnswer::Failed(format!("The file dialog failed: {}", why.message())),
        }
    })
}

/// # Safety
/// COM is initialised on this thread, single-threaded.
unsafe fn show(request: &PickRequest, owner: HWND) -> windows::core::Result<Vec<String>> {
    unsafe {
        if request.op == PickOp::Save {
            let dialog: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER)?;
            prepare(&dialog.clone().into(), request, FOS_OVERWRITEPROMPT)?;
            dialog.Show(Some(owner))?;
            return Ok(vec![path_of(&dialog.GetResult()?)?]);
        }
        let mode = match request.op {
            PickOp::OpenMultiple => FOS_ALLOWMULTISELECT,
            PickOp::OpenDirectory => FOS_PICKFOLDERS,
            PickOp::Open | PickOp::Save => FILEOPENDIALOGOPTIONS(0),
        };
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        prepare(&dialog.clone().into(), request, mode)?;
        dialog.Show(Some(owner))?;
        let items = dialog.GetResults()?;
        (0..items.GetCount()?).map(|at| path_of(&items.GetItemAt(at)?)).collect()
    }
}

/// Title, folder, name and types, each as a value of its own.
unsafe fn prepare(dialog: &IFileDialog, request: &PickRequest, mode: FILEOPENDIALOGOPTIONS) -> windows::core::Result<()> {
    unsafe {
        dialog.SetOptions(dialog.GetOptions()? | mode | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST | FOS_NOCHANGEDIR)?;
        dialog.SetTitle(&HSTRING::from(request.title.as_str()))?;
        let start = native_dialog::start_of(request.default_location.as_deref());
        if let Some(folder) = &start.folder {
            // a folder that is gone by now leaves the dialog in its last one
            if let Some(item) = item_of(folder) {
                dialog.SetFolder(&item)?;
            }
        }
        if let (PickOp::Save, Some(name)) = (request.op, &start.name) {
            dialog.SetFileName(&HSTRING::from(name.as_str()))?;
        }
        if request.op == PickOp::OpenDirectory {
            return Ok(());
        }
        let types: Vec<(HSTRING, HSTRING)> = request
            .filters
            .iter()
            .filter_map(|(name, patterns)| {
                let endings = native_dialog::endings(patterns);
                let spec = endings.iter().map(|e| format!("*.{e}")).collect::<Vec<_>>().join(";");
                (!spec.is_empty()).then(|| {
                    let name = if name.is_empty() { &spec } else { name };
                    (HSTRING::from(name.as_str()), HSTRING::from(spec.as_str()))
                })
            })
            .collect();
        if !types.is_empty() {
            let specs: Vec<COMDLG_FILTERSPEC> = types
                .iter()
                .map(|(name, spec)| COMDLG_FILTERSPEC {
                    pszName: PCWSTR(name.as_ptr()),
                    pszSpec: PCWSTR(spec.as_ptr()),
                })
                .collect();
            dialog.SetFileTypes(&specs)?;
        }
        Ok(())
    }
}

/// The shell's item for a folder.
fn item_of(folder: &std::path::Path) -> Option<IShellItem> {
    let shell = library("shell32.dll").ok()?;
    let create: CreateItem = function(&shell, "SHCreateItemFromParsingName").ok()?;
    let path = HSTRING::from(folder.as_os_str());
    let mut item = core::ptr::null_mut();
    // SAFETY: the path ends with a zero and lives until the call returns; `item` gets an `IShellItem`, which is what is asked for.
    unsafe {
        let made = create(PCWSTR(path.as_ptr()), core::ptr::null_mut(), &IShellItem::IID, &raw mut item);
        (made.is_ok() && !item.is_null()).then(|| IShellItem::from_raw(item))
    }
}

unsafe fn path_of(item: &IShellItem) -> windows::core::Result<String> {
    unsafe {
        let text: PWSTR = item.GetDisplayName(SIGDN_FILESYSPATH)?;
        let path = text.to_string();
        CoTaskMemFree(Some(text.0.cast()));
        path.map_err(windows::core::Error::from)
    }
}

/// Opens the colour dialog. `owner` is the window that asked, 0 for none.
pub fn color(request: ColorRequest, owner: isize) -> PendingDialog<[u8; 3]> {
    on_a_thread(owner, move |owner| {
        choose_color(request.start, owner).unwrap_or_else(DialogAnswer::NoDialog)
    })
}

fn choose_color(start: [u8; 3], owner: HWND) -> Result<DialogAnswer<[u8; 3]>, String> {
    let dialogs = library("comdlg32.dll")?;
    let choose: ChooseColor = function(&dialogs, "ChooseColorW")?;
    let last_error: LastDialogError = function(&dialogs, "CommDlgExtendedError")?;
    let [r, g, b] = start.map(u32::from);
    let mut own_colors = [COLORREF(0x00FF_FFFF); 16];
    let mut ask = CHOOSECOLORW {
        lStructSize: u32::try_from(size_of::<CHOOSECOLORW>()).unwrap_or_default(),
        hwndOwner: owner,
        rgbResult: COLORREF(r | g << 8 | b << 16),
        lpCustColors: own_colors.as_mut_ptr(),
        Flags: CC_RGBINIT | CC_FULLOPEN,
        ..Default::default()
    };
    // SAFETY: the structure and the sixteen colours live until the call returns.
    if unsafe { choose(&raw mut ask) } != 0 {
        let [r, g, b, _] = ask.rgbResult.0.to_le_bytes();
        return Ok(DialogAnswer::Chosen([r, g, b]));
    }
    // SAFETY: no argument; the last error of this thread's dialog, 0 after a cancel.
    Ok(match unsafe { last_error() } {
        0 => DialogAnswer::Cancelled,
        code => DialogAnswer::Failed(format!("The colour dialog failed (code {code}).")),
    })
}

/// Shows a message in front of every window, and waits.
///
/// The box runs on a thread of its own and has no owner. On the thread of the window, `MessageBoxW` would hand this window its timers
/// and its repaints while the callback that shows the message still works on it.
pub fn message(message: Message<'_>) -> DialogAnswer<()> {
    let icon = match message.icon {
        MsgBoxIcon::Error => 0x10,
        MsgBoxIcon::Question => 0x20,
        MsgBoxIcon::Warning => 0x30,
        MsgBoxIcon::Info => 0x40,
    };
    let buttons = match message.buttons {
        Buttons::Ok => 0,
        Buttons::OkCancel => 1,
        Buttons::YesNo => 4,
    };
    let (text, title) = (wide(message.text), wide(message.title));
    let shows = std::thread::Builder::new()
        .name("azul-message".to_string())
        .spawn(move || show_message(&text, &title, icon | buttons).unwrap_or_else(DialogAnswer::NoDialog));
    match shows.map(std::thread::JoinHandle::join) {
        Ok(Ok(answer)) => answer,
        Ok(Err(_)) => DialogAnswer::Failed("The system could not show a message.".to_string()),
        Err(why) => DialogAnswer::NoDialog(format!("The system could not show a message: {why}")),
    }
}

/// A text that ends with a zero. A zero inside it would cut it off.
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().filter(|c| *c != 0).chain(Some(0)).collect()
}

fn show_message(text: &[u16], title: &[u16], kind: u32) -> Result<DialogAnswer<()>, String> {
    /// `MB_SETFOREGROUND | MB_TOPMOST`
    const IN_FRONT: u32 = 0x1_0000 | 0x4_0000;
    const IDOK: i32 = 1;
    const IDYES: i32 = 6;
    let user = library("user32.dll")?;
    let show: MessageBox = function(&user, "MessageBoxW")?;
    // SAFETY: both texts end with a zero and live until the call returns; the box has no owner.
    Ok(
        match unsafe { show(core::ptr::null_mut(), text.as_ptr(), title.as_ptr(), kind | IN_FRONT) } {
            0 => DialogAnswer::NoDialog("The system could not show a message.".to_string()),
            IDOK | IDYES => DialogAnswer::Chosen(()),
            _ => DialogAnswer::Cancelled,
        },
    )
}
