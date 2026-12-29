//! `ShellExecuteW` opens a target as a double click does. It is looked up when the first target is opened.

use core::ffi::c_void;

use azul_core::opener::Target;

use crate::desktop::shell2::{common::dlopen::DynamicLibrary as _, windows::dlopen::DynamicLibrary};

/// Owner window, verb, file, parameters, folder, how to show it.
type ShellExecute = unsafe extern "system" fn(*mut c_void, *const u16, *const u16, *const u16, *const u16, i32) -> *mut c_void;

const SHOW_NORMAL: i32 = 1;
/// Everything up to 32 is an error code.
const LAST_ERROR: usize = 32;

pub(super) fn open(target: Target<'_>) -> bool {
    let (Target::Address(text) | Target::Path(text)) = target;
    let file: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
    super::on_its_own_thread(move || {
        let Ok(shell) = DynamicLibrary::load("shell32.dll") else {
            return false;
        };
        // SAFETY: the type is the one that the header of Windows gives this function.
        let Ok(execute) = (unsafe { shell.get_symbol::<ShellExecute>("ShellExecuteW") }) else {
            return false;
        };
        let null = core::ptr::null();
        // SAFETY: `file` ends with a zero and lives until the call returns; the other pointers may be null.
        let code = unsafe { execute(core::ptr::null_mut(), null, file.as_ptr(), null, null, SHOW_NORMAL) } as usize;
        if code <= LAST_ERROR {
            eprintln!("[azul][opener] ShellExecuteW: {code}");
        }
        code > LAST_ERROR
    })
}
