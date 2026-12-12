//! The part of `libloading` that rustc uses, over the dlfcn functions of the C library.
//! The real crate has no code for WASI. WASIX has dlopen and dlsym in its libc, so this is enough
//! to load a proc-macro library into the compiler. Written for this build; it replaces `libloading`
//! only through `[patch.crates-io]` in the root Cargo.toml of the rust tree.
use std::ffi::{CStr, CString, OsStr, c_char, c_int, c_void};
use std::fmt;
use std::marker::PhantomData;
use std::ops::Deref;

unsafe extern "C" {
    fn dlopen(file: *const c_char, mode: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlerror() -> *const c_char;
    fn dlclose(handle: *mut c_void) -> c_int;
}

// the values of musl and of the WASIX libc
const RTLD_NOW: c_int = 2;
const RTLD_LOCAL: c_int = 0;

/// What the C library says about the last failure.
#[derive(Debug)]
pub struct DlDescription(String);

impl fmt::Display for DlDescription {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Only here so that code which matches on the Windows variant still compiles.
#[derive(Debug)]
pub struct WindowsError(());

impl fmt::Display for WindowsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("windows error")
    }
}

impl std::error::Error for WindowsError {}

#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    DlOpen { desc: DlDescription },
    DlOpenUnknown,
    DlSym { desc: DlDescription },
    DlSymUnknown,
    DlClose { desc: DlDescription },
    DlCloseUnknown,
    LoadLibraryExW { source: WindowsError },
    CreateCString { source: std::ffi::NulError },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::DlOpen { desc } | Error::DlSym { desc } | Error::DlClose { desc } => write!(f, "{desc}"),
            Error::DlOpenUnknown => f.write_str("dlopen failed, but no error message"),
            Error::DlSymUnknown => f.write_str("dlsym failed, but no error message"),
            Error::DlCloseUnknown => f.write_str("dlclose failed, but no error message"),
            Error::LoadLibraryExW { .. } => f.write_str("LoadLibraryExW failed"),
            Error::CreateCString { .. } => f.write_str("a string with a nul byte cannot be passed to the C library"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::LoadLibraryExW { source } => Some(source),
            Error::CreateCString { source } => Some(source),
            _ => None,
        }
    }
}

fn last_error(unknown: Error, make: fn(DlDescription) -> Error) -> Error {
    let p = unsafe { dlerror() };
    if p.is_null() {
        unknown
    } else {
        make(DlDescription(unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()))
    }
}

fn cstring(bytes: &[u8]) -> Result<CString, Error> {
    match CStr::from_bytes_with_nul(bytes) {
        Ok(c) => Ok(c.to_owned()),
        Err(_) => CString::new(bytes).map_err(|source| Error::CreateCString { source }),
    }
}

pub struct Library {
    handle: *mut c_void,
}

unsafe impl Send for Library {}
unsafe impl Sync for Library {}

impl Library {
    pub unsafe fn new<P: AsRef<OsStr>>(filename: P) -> Result<Library, Error> {
        let name = cstring(filename.as_ref().as_encoded_bytes())?;
        let handle = unsafe { dlopen(name.as_ptr(), RTLD_NOW | RTLD_LOCAL) };
        if handle.is_null() {
            Err(last_error(Error::DlOpenUnknown, |desc| Error::DlOpen { desc }))
        } else {
            Ok(Library { handle })
        }
    }

    pub unsafe fn get<'lib, T>(&'lib self, symbol: &[u8]) -> Result<Symbol<'lib, T>, Error> {
        let name = cstring(symbol)?;
        // an old error must not be taken for the answer of this call
        unsafe { dlerror() };
        let ptr = unsafe { dlsym(self.handle, name.as_ptr()) };
        if ptr.is_null() {
            Err(last_error(Error::DlSymUnknown, |desc| Error::DlSym { desc }))
        } else {
            Ok(Symbol { ptr, library: PhantomData, kind: PhantomData })
        }
    }

    pub fn close(self) -> Result<(), Error> {
        let handle = self.handle;
        std::mem::forget(self);
        if unsafe { dlclose(handle) } == 0 { Ok(()) } else { Err(last_error(Error::DlCloseUnknown, |desc| Error::DlClose { desc })) }
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        unsafe { dlclose(self.handle) };
    }
}

impl fmt::Debug for Library {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Library@{:p}", self.handle)
    }
}

pub struct Symbol<'lib, T: 'lib> {
    ptr: *mut c_void,
    library: PhantomData<&'lib Library>,
    kind: PhantomData<T>,
}

/// The symbol without the lifetime of its library.
pub struct RawSymbol<T> {
    ptr: *mut c_void,
    kind: PhantomData<T>,
}

impl<'lib, T> Symbol<'lib, T> {
    pub fn into_raw(self) -> RawSymbol<T> {
        RawSymbol { ptr: self.ptr, kind: PhantomData }
    }

    pub fn try_as_raw_ptr(self) -> Option<*mut c_void> {
        Some(self.ptr)
    }
}

impl<'lib, T> Deref for Symbol<'lib, T> {
    type Target = T;
    fn deref(&self) -> &T {
        unsafe { &*(&self.ptr as *const *mut c_void as *const T) }
    }
}

impl<T> Deref for RawSymbol<T> {
    type Target = T;
    fn deref(&self) -> &T {
        unsafe { &*(&self.ptr as *const *mut c_void as *const T) }
    }
}

impl<'lib, T> Clone for Symbol<'lib, T> {
    fn clone(&self) -> Self {
        Symbol { ptr: self.ptr, library: PhantomData, kind: PhantomData }
    }
}

unsafe impl<'lib, T: Send> Send for Symbol<'lib, T> {}
unsafe impl<'lib, T: Sync> Sync for Symbol<'lib, T> {}
unsafe impl<T: Send> Send for RawSymbol<T> {}
unsafe impl<T: Sync> Sync for RawSymbol<T> {}
