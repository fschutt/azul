//! Takes the libraries of Windows from the folder of Windows only.
//!
//! Windows looks for a library beside the program first. A program that a person starts from the Downloads folder would load a `dxgi.dll` or a
//! `userenv.dll` that a web page put there, and run its code. There are three moments when a library is loaded, and each has its answer here:
//!
//! - Before the first line of the program: Windows loads what stands in the import list. [`own_imports!`] keeps the functions of libraries out of
//!   that list that Windows would look for beside the program. `scripts/ci/windows_imports.py` reads the list of a finished program.
//! - The first line of `main`: [`system_folder_only`] tells Windows to look in its own folder from now on. This also covers a library that Windows
//!   or a crate loads later by its bare name.
//! - Later, by name: [`load`] asks for the file with its folder, `C:\Windows\System32\dxgi.dll`.
//!
//! Linux and the Mac do not look beside the program for a library, so there the calls do nothing.

extern crate alloc;

// One source for this crate and for azul: `azul-core` goes to crates.io and can use no crate that stays here.
#[path = "../../../core/src/system_dll.rs"]
mod system_dll;

#[cfg(windows)]
pub use system_dll::load;
pub use system_dll::NotLoaded;

pub mod own_imports;

/// The first act of a program: from now on Windows looks for a library in its own folder only, unless a full path is given.
///
/// # Errors
/// The number of the error, when Windows refuses it.
pub fn system_folder_only() -> Result<(), u32> {
    #[cfg(windows)]
    {
        extern "system" {
            fn SetDefaultDllDirectories(places: u32) -> i32;
            fn GetLastError() -> u32;
        }
        const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x800;
        // SAFETY: a number is handed over, and the error is read right after the call that failed.
        unsafe {
            if SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) == 0 {
                return Err(GetLastError());
            }
        }
    }
    Ok(())
}
