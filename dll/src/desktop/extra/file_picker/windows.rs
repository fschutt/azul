//! The file and colour dialogs of Windows: `IFileOpenDialog`, `IFileSaveDialog` and `ChooseColorW`.
//!
//! `Show` returns only when the person has answered, so each dialog has a thread of its own. The window that asked is its owner:
//! it takes no input while the dialog is open, and it goes on painting.

use azul_layout::desktop::{
    file_picker::{PickOp, PickRequest},
    native_dialog::{self, ColorRequest, DialogAnswer, PendingDialog},
};
use windows::{
    core::{HRESULT, HSTRING, PCWSTR, PWSTR},
    Win32::{
        Foundation::{COLORREF, HWND},
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
            COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
        },
        UI::{
            Controls::Dialogs::{ChooseColorW, CommDlgExtendedError, CC_FULLOPEN, CC_RGBINIT, CHOOSECOLORW},
            Input::KeyboardAndMouse::GetActiveWindow,
            Shell::{
                Common::COMDLG_FILTERSPEC, FileOpenDialog, FileSaveDialog, IFileDialog, IFileOpenDialog,
                IFileSaveDialog, IShellItem, SHCreateItemFromParsingName, FILEOPENDIALOGOPTIONS, FOS_ALLOWMULTISELECT,
                FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR, FOS_OVERWRITEPROMPT, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS,
                SIGDN_FILESYSPATH,
            },
        },
    },
};

/// `HRESULT_FROM_WIN32(ERROR_CANCELLED)`: the person closed the dialog.
const CANCELLED: HRESULT = HRESULT(0x8007_04C7_u32.cast_signed());
/// The class is not on this computer. Example: Windows Server Core, which has no shell.
const NOT_REGISTERED: HRESULT = HRESULT(0x8004_0154_u32.cast_signed());

/// The window of the calling thread that has the focus; the owner of a dialog.
fn owner() -> isize {
    // SAFETY: takes no argument and answers with null when this thread has no active window.
    unsafe { GetActiveWindow() }.0 as isize
}

/// Runs `show` on a thread of its own, with COM ready.
fn on_a_thread<T: Send + 'static>(show: impl FnOnce(HWND) -> DialogAnswer<T> + Send + 'static) -> PendingDialog<T> {
    let owner = owner();
    let (reply, pending) = native_dialog::pending();
    let started = std::thread::Builder::new().name("azul-dialog".to_string()).spawn(move || {
        // SAFETY: a new thread that has not chosen an apartment; paired with `CoUninitialize` below.
        let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        reply.give(show(HWND(owner as *mut core::ffi::c_void)));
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

/// Opens the dialog for `request`.
pub fn pick(request: PickRequest) -> PendingDialog<Vec<String>> {
    on_a_thread(move |owner| {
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
            // a folder that Windows does not know as an item (gone since) leaves the dialog in its last one
            let item = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(folder.as_os_str()), None);
            if let Ok(item) = item {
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
                .map(|(name, spec)| COMDLG_FILTERSPEC { pszName: PCWSTR(name.as_ptr()), pszSpec: PCWSTR(spec.as_ptr()) })
                .collect();
            dialog.SetFileTypes(&specs)?;
        }
        Ok(())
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

/// Opens the colour dialog.
pub fn color(request: ColorRequest) -> PendingDialog<[u8; 3]> {
    on_a_thread(move |owner| {
        let [r, g, b] = request.start.map(u32::from);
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
        if unsafe { ChooseColorW(&raw mut ask) }.as_bool() {
            let [r, g, b, _] = ask.rgbResult.0.to_le_bytes();
            return DialogAnswer::Chosen([r, g, b]);
        }
        // SAFETY: no argument; the last error of this thread's dialog, 0 after a cancel.
        match unsafe { CommDlgExtendedError() }.0 {
            0 => DialogAnswer::Cancelled,
            code => DialogAnswer::Failed(format!("The colour dialog failed (code {code}).")),
        }
    })
}
