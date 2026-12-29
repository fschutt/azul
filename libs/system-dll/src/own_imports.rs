//! Functions of Windows that the standard library and other crates call, taken from the folder of Windows when they are called first.
//!
//! `getrandom` calls `BCryptGenRandom`, so the linker writes `bcrypt.dll` into the import list, and Windows loads a `bcrypt.dll` that lies beside
//! the program. [`own_imports!`](crate::own_imports!) in the `main.rs` of a program gives the linker functions of the same names. It then has no
//! need of the import library, and the name is not in the list. This works for each crate of the program, the standard library included, without a
//! change in them.

#[cfg(windows)]
use core::{
    ffi::{c_void, CStr},
    ptr::NonNull,
    sync::atomic::{AtomicPtr, Ordering},
};

/// A function of a library of Windows. Its address is looked up at the first call and kept: it stays the same while the program runs.
#[cfg(windows)]
pub struct Function {
    library: &'static str,
    name: &'static CStr,
    address: AtomicPtr<c_void>,
}

#[cfg(windows)]
impl Function {
    /// `name` in the library `library`, for example `userenv.dll`.
    #[must_use]
    pub const fn new(library: &'static str, name: &'static CStr) -> Self {
        Self { library, name, address: AtomicPtr::new(core::ptr::null_mut()) }
    }

    /// Where the function is.
    ///
    /// # Errors
    /// This Windows has no such library, or the library no such function.
    pub fn address(&self) -> Result<NonNull<c_void>, crate::NotLoaded> {
        extern "system" {
            fn GetProcAddress(module: *mut c_void, name: *const core::ffi::c_char) -> *mut c_void;
            fn GetLastError() -> u32;
        }
        if let Some(address) = NonNull::new(self.address.load(Ordering::Acquire)) {
            return Ok(address);
        }
        let module = crate::load(self.library)?;
        // SAFETY: a module that was loaded just now, and a name with a zero at its end. The error is read right after the call that failed.
        let address = NonNull::new(unsafe { GetProcAddress(module.as_ptr(), self.name.as_ptr()) })
            .ok_or_else(|| crate::NotLoaded::Refused(unsafe { GetLastError() }))?;
        self.address.store(address.as_ptr(), Ordering::Release);
        Ok(address)
    }
}

/// The functions behind the names that [`own_imports!`](crate::own_imports!) gives to the linker.
#[cfg(all(windows, target_pointer_width = "64"))]
pub mod functions {
    use core::ffi::c_void;

    use super::Function;

    extern "system" {
        fn SetLastError(error: u32);
    }

    /// `BCryptGenRandom`: random bytes. `STATUS_DLL_NOT_FOUND` when the library could not be loaded, and every caller takes a negative answer as
    /// "no random bytes".
    ///
    /// # Safety
    /// As the function of Windows: `buffer` has room for `size` bytes.
    pub unsafe fn bcrypt_gen_random(algorithm: *mut c_void, buffer: *mut u8, size: u32, flags: u32) -> i32 {
        type Call = unsafe extern "system" fn(*mut c_void, *mut u8, u32, u32) -> i32;
        static FUNCTION: Function = Function::new("bcrypt.dll", c"BCryptGenRandom");
        const STATUS_DLL_NOT_FOUND: i32 = 0xC000_0135_u32 as i32;
        FUNCTION.address().map_or(STATUS_DLL_NOT_FOUND, |address| {
            // SAFETY: the address of this function, with its type; the caller keeps what it asks for.
            unsafe { core::mem::transmute::<*mut c_void, Call>(address.as_ptr())(algorithm, buffer, size, flags) }
        })
    }

    /// `GetUserProfileDirectoryW`: the home folder of the user, for `std::env::home_dir`. "No" with error 126 when the library could not be loaded.
    ///
    /// # Safety
    /// As the function of Windows: `folder` has room for `*size` characters.
    pub unsafe fn get_user_profile_directory(token: *mut c_void, folder: *mut u16, size: *mut u32) -> i32 {
        type Call = unsafe extern "system" fn(*mut c_void, *mut u16, *mut u32) -> i32;
        static FUNCTION: Function = Function::new("userenv.dll", c"GetUserProfileDirectoryW");
        const ERROR_MOD_NOT_FOUND: u32 = 126;
        match FUNCTION.address() {
            // SAFETY: the address of this function, with its type; the caller keeps what it asks for.
            Ok(address) => unsafe { core::mem::transmute::<*mut c_void, Call>(address.as_ptr())(token, folder, size) },
            Err(_) => {
                // SAFETY: a number is handed over.
                unsafe { SetLastError(ERROR_MOD_NOT_FOUND) };
                0
            }
        }
    }
}

/// Gives the linker its own functions in place of those from `bcrypt.dll` and `userenv.dll`, so that neither library is in the import list.
///
/// It stands once in the `main.rs` of a program, and not in a library: the linker takes the files of the program first, and with them these names,
/// before it opens the import library that a crate brings. Each function has two names, because a call goes either to `BCryptGenRandom` or through
/// the address in `__imp_BCryptGenRandom`.
#[macro_export]
macro_rules! own_imports {
    () => {
        #[cfg(all(windows, target_pointer_width = "64"))]
        #[allow(non_snake_case, non_upper_case_globals, unsafe_code)]
        mod own_imports {
            use ::core::ffi::c_void;
            use $crate::own_imports::functions;

            #[no_mangle]
            unsafe extern "system" fn BCryptGenRandom(algorithm: *mut c_void, buffer: *mut u8, size: u32, flags: u32) -> i32 {
                // SAFETY: what the caller promised to the function of Windows.
                unsafe { functions::bcrypt_gen_random(algorithm, buffer, size, flags) }
            }
            #[used]
            #[no_mangle]
            static __imp_BCryptGenRandom: unsafe extern "system" fn(*mut c_void, *mut u8, u32, u32) -> i32 = BCryptGenRandom;

            #[no_mangle]
            unsafe extern "system" fn GetUserProfileDirectoryW(token: *mut c_void, folder: *mut u16, size: *mut u32) -> i32 {
                // SAFETY: what the caller promised to the function of Windows.
                unsafe { functions::get_user_profile_directory(token, folder, size) }
            }
            #[used]
            #[no_mangle]
            static __imp_GetUserProfileDirectoryW: unsafe extern "system" fn(*mut c_void, *mut u16, *mut u32) -> i32 = GetUserProfileDirectoryW;
        }
    };
}
