//! Opens the runtime at run time: `libazul_localai_candle` (a cdylib, built from `libs/localai-candle`, which carries candle and
//! is not part of this workspace) is loaded after the person turned the on-device AI on, and its C surface is wrapped as the two
//! traits of [`crate::ask`]. Feature `loader`; no new dependency: the calls of the system loader are declared here.
//!
//! * The library is never unloaded. Its worker threads may still be running code from it, and unmapping that is a crash. The memory
//!   of a model is freed when its handle is dropped; the code stays mapped until the process ends.
//! * It checks the version of the surface and, before it loads a model, whether this CPU can run the build (the x86-64 build needs
//!   AVX2). Both are errors with a sentence, not a crash.
//! * iOS does not load a library the app did not ship; there the runtime is linked into the app and this module is not used.
//!
//! The C surface is documented in `azul-localai-candle/src/ffi.rs`.

use std::{
    ffi::{c_char, c_void, CStr, CString},
    panic::{catch_unwind, AssertUnwindSafe},
    path::Path,
    sync::Arc,
};

use crate::{
    ask::{AiError, Classifier, Flow, GenLimits, Generated, Generator},
    limits::Note,
};

/// The version of the C surface this module speaks.
pub const ABI_VERSION: u32 = 1;

/// Longest text one generation may bring back through the buffer (the text is also collected from the stream).
const MAX_OUT_BYTES: usize = 4 << 20;

/// Why the runtime could not be opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoaderError {
    /// The system loader refused the file: its sentence.
    Open(String),
    /// The library has no function of this name: it is not the runtime, or an older one.
    MissingSymbol(String),
    /// The runtime speaks another version of the surface.
    AbiMismatch { found: u32 },
    /// This CPU cannot run the runtime.
    CpuNotSupported,
}

impl std::fmt::Display for LoaderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Open(s) => write!(f, "the runtime cannot be opened: {s}"),
            Self::MissingSymbol(name) => write!(f, "the library has no {name}: it is not the on-device AI runtime"),
            Self::AbiMismatch { found } => write!(f, "the runtime speaks version {found} of its interface, this app version {ABI_VERSION}"),
            Self::CpuNotSupported => write!(f, "this processor cannot run the on-device AI runtime"),
        }
    }
}

impl std::error::Error for LoaderError {}

impl From<LoaderError> for AiError {
    fn from(e: LoaderError) -> Self {
        match e {
            LoaderError::CpuNotSupported => AiError::NoModel,
            other => AiError::Backend(other.to_string()),
        }
    }
}

#[cfg(unix)]
mod sys {
    use std::{
        ffi::{c_char, c_int, c_void, CStr, CString},
        os::unix::ffi::OsStrExt,
        path::Path,
    };

    extern "C" {
        fn dlopen(filename: *const c_char, flag: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
        fn dlerror() -> *const c_char;
    }

    const RTLD_NOW: c_int = 2;
    #[cfg(target_vendor = "apple")]
    const RTLD_LOCAL: c_int = 4;
    #[cfg(not(target_vendor = "apple"))]
    const RTLD_LOCAL: c_int = 0;

    pub struct Lib(*mut c_void);

    fn last_error() -> String {
        // SAFETY: dlerror returns null or a NUL-terminated string that is valid until the next call of it on this thread.
        unsafe {
            let e = dlerror();
            if e.is_null() {
                "unknown error".to_string()
            } else {
                CStr::from_ptr(e).to_string_lossy().into_owned()
            }
        }
    }

    impl Lib {
        pub fn open(path: &Path) -> Result<Self, String> {
            let c = CString::new(path.as_os_str().as_bytes()).map_err(|_| "the path holds a NUL".to_string())?;
            // SAFETY: `c` is a NUL-terminated path; dlopen has no other precondition.
            let h = unsafe { dlopen(c.as_ptr(), RTLD_NOW | RTLD_LOCAL) };
            if h.is_null() {
                Err(last_error())
            } else {
                Ok(Self(h))
            }
        }

        pub fn symbol(&self, name: &CStr) -> Option<*mut c_void> {
            // SAFETY: the handle came from dlopen and is never closed; `name` is NUL-terminated.
            let p = unsafe { dlsym(self.0, name.as_ptr()) };
            (!p.is_null()).then_some(p)
        }
    }
}

#[cfg(windows)]
mod sys {
    use std::{
        ffi::{c_char, c_void, CStr},
        os::windows::ffi::OsStrExt,
        path::Path,
    };

    extern "system" {
        fn LoadLibraryExW(name: *const u16, reserved: *mut c_void, flags: u32) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
        fn GetLastError() -> u32;
    }

    pub struct Lib(*mut c_void);

    impl Lib {
        pub fn open(path: &Path) -> Result<Self, String> {
            let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
            /// For a full path: what the library itself needs is looked for in its own folder, and not beside the program.
            const LOAD_WITH_ALTERED_SEARCH_PATH: u32 = 0x8;
            // SAFETY: `wide` is a NUL-terminated UTF-16 path.
            let h = unsafe { LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), LOAD_WITH_ALTERED_SEARCH_PATH) };
            if h.is_null() {
                // SAFETY: no precondition.
                Err(format!("Windows refused the library with error {}", unsafe { GetLastError() }))
            } else {
                Ok(Self(h))
            }
        }

        pub fn symbol(&self, name: &CStr) -> Option<*mut c_void> {
            // SAFETY: the handle came from LoadLibraryExW and is never freed; `name` is NUL-terminated.
            let p = unsafe { GetProcAddress(self.0, name.as_ptr()) };
            (!p.is_null()).then_some(p)
        }
    }
}

// A module handle is a process-wide token, and dlsym / GetProcAddress may be called from any thread.
unsafe impl Send for sys::Lib {}
unsafe impl Sync for sys::Lib {}

type CancelFn = Option<unsafe extern "C" fn(*mut c_void) -> i32>;
type TextFn = Option<unsafe extern "C" fn(*const u8, usize, *mut c_void) -> i32>;
type NewFn = unsafe extern "C" fn(*const c_char, *const c_char, *const c_char, *mut *mut c_void, *mut c_char, usize) -> i32;
type FreeFn = unsafe extern "C" fn(*mut c_void);
type GenerateFn = unsafe extern "C" fn(
    *mut c_void,
    *const u8,
    usize,
    *const u8,
    usize,
    u32,
    u32,
    CancelFn,
    *mut c_void,
    TextFn,
    *mut c_void,
    *mut u8,
    usize,
    *mut GenResult,
    *mut c_char,
    usize,
) -> i32;
type AskFn = unsafe extern "C" fn(*mut c_void, *const u8, usize, *const *const u8, *const usize, usize, CancelFn, *mut c_void, *mut f32, *mut c_char, usize) -> i32;

/// `AzlGenResult` of the C surface.
#[repr(C)]
#[derive(Default)]
struct GenResult {
    text_len: usize,
    prompt_tokens: u32,
    new_tokens: u32,
    cut_short: i32,
    text_truncated: i32,
}

struct Api {
    cpu_ok: unsafe extern "C" fn() -> i32,
    generator_new: NewFn,
    generator_free: FreeFn,
    generate: GenerateFn,
    kev_new: NewFn,
    kev_free: FreeFn,
    kev_ask: AskFn,
}

struct Inner {
    api: Api,
    // kept so the code stays mapped; never closed (see the module doc)
    _lib: sys::Lib,
}

/// The opened runtime. Cheap to clone; a model handle keeps it alive.
#[derive(Clone)]
pub struct Runtime {
    inner: Arc<Inner>,
}

macro_rules! symbol {
    ($lib:expr, $name:literal, $ty:ty) => {{
        let name = CStr::from_bytes_with_nul(concat!($name, "\0").as_bytes()).expect("a symbol name without NUL inside");
        match $lib.symbol(name) {
            // SAFETY: the surface documents this symbol with this signature; the version check below guards the pairing.
            Some(p) => unsafe { std::mem::transmute::<*mut c_void, $ty>(p) },
            None => return Err(LoaderError::MissingSymbol($name.to_string())),
        }
    }};
}

impl Runtime {
    /// Opens the library at `path` and checks the version of its surface and the CPU.
    ///
    /// # Errors
    ///
    /// [`LoaderError`].
    pub fn open(path: &Path) -> Result<Self, LoaderError> {
        let lib = sys::Lib::open(path).map_err(LoaderError::Open)?;
        let abi_version = symbol!(lib, "azl_abi_version", unsafe extern "C" fn() -> u32);
        // SAFETY: a function of the runtime with no arguments.
        let found = unsafe { abi_version() };
        if found != ABI_VERSION {
            return Err(LoaderError::AbiMismatch { found });
        }
        let api = Api {
            cpu_ok: symbol!(lib, "azl_cpu_ok", unsafe extern "C" fn() -> i32),
            generator_new: symbol!(lib, "azl_generator_new", NewFn),
            generator_free: symbol!(lib, "azl_generator_free", FreeFn),
            generate: symbol!(lib, "azl_generate", GenerateFn),
            kev_new: symbol!(lib, "azl_kev_new", NewFn),
            kev_free: symbol!(lib, "azl_kev_free", FreeFn),
            kev_ask: symbol!(lib, "azl_kev_ask", AskFn),
        };
        let runtime = Self { inner: Arc::new(Inner { api, _lib: lib }) };
        if !runtime.cpu_ok() {
            return Err(LoaderError::CpuNotSupported);
        }
        Ok(runtime)
    }

    /// Whether this CPU can run the runtime.
    #[must_use]
    pub fn cpu_ok(&self) -> bool {
        // SAFETY: a function of the runtime with no arguments.
        unsafe { (self.inner.api.cpu_ok)() != 0 }
    }

    /// Loads a Qwen3 GGUF file as a generator.
    ///
    /// # Errors
    ///
    /// [`AiError`]: a file is missing or is not what it should be.
    pub fn generator(&self, gguf: &Path, tokenizer_json: &Path, version: &str) -> Result<LoadedGenerator, AiError> {
        let handle = self.create(self.inner.api.generator_new, gguf, tokenizer_json, version)?;
        Ok(LoadedGenerator { runtime: self.clone(), handle, version: version.to_string() })
    }

    /// Loads a Kev GGUF file as a classifier.
    ///
    /// # Errors
    ///
    /// [`AiError`]: a file is missing or is not a Kev file.
    pub fn kev(&self, gguf: &Path, tokenizer_json: &Path, version: &str) -> Result<LoadedKev, AiError> {
        let handle = self.create(self.inner.api.kev_new, gguf, tokenizer_json, version)?;
        Ok(LoadedKev { runtime: self.clone(), handle, version: version.to_string() })
    }

    fn create(&self, new: NewFn, gguf: &Path, tokenizer_json: &Path, version: &str) -> Result<*mut c_void, AiError> {
        let to_c = |s: &str| CString::new(s).map_err(|_| AiError::Backend("a path or the version holds a NUL".to_string()));
        let utf8 = |p: &Path| p.to_str().map(str::to_string).ok_or_else(|| AiError::Backend(format!("{} is not UTF-8", p.display())));
        let (gguf, tokenizer, version) = (to_c(&utf8(gguf)?)?, to_c(&utf8(tokenizer_json)?)?, to_c(version)?);
        let mut handle: *mut c_void = std::ptr::null_mut();
        let mut err = [0 as c_char; 512];
        // SAFETY: NUL-terminated strings, a writable pointer for the handle and a writable buffer with its size.
        let code = unsafe { new(gguf.as_ptr(), tokenizer.as_ptr(), version.as_ptr(), &mut handle, err.as_mut_ptr(), err.len()) };
        if code != 0 || handle.is_null() {
            return Err(error_of(code, &err));
        }
        Ok(handle)
    }
}

/// The error of a call: the code, and the sentence the runtime wrote.
fn error_of(code: i32, err: &[c_char]) -> AiError {
    // SAFETY: every call of the runtime NUL-terminates what it writes, and the buffers start zeroed.
    let sentence = unsafe { CStr::from_ptr(err.as_ptr()) }.to_string_lossy().into_owned();
    match code {
        2 => AiError::NoModel,
        3 => AiError::Cancelled,
        4 => AiError::TooLarge(Note { key: "ai-error-too-large", asked: 0, used: 0 }),
        _ => AiError::Backend(if sentence.is_empty() { format!("the runtime failed with code {code}") } else { sentence }),
    }
}

/// The caller's `cancel`, for the C call: `user` points to a `&dyn Fn() -> bool`.
unsafe extern "C" fn cancel_trampoline(user: *mut c_void) -> i32 {
    // SAFETY: `user` is the address of a `&dyn Fn() -> bool` that lives for the whole call.
    let f = unsafe { &*(user as *const &dyn Fn() -> bool) };
    // a panic must not unwind through C: stop instead
    catch_unwind(AssertUnwindSafe(|| i32::from(f()))).unwrap_or(1)
}

/// What the stream callback needs: the caller's function, and the last text it was given.
struct Stream<'a> {
    on_text: &'a mut dyn FnMut(&str) -> Flow,
    last: String,
}

unsafe extern "C" fn text_trampoline(text: *const u8, len: usize, user: *mut c_void) -> i32 {
    // SAFETY: `user` is the address of a `Stream` that lives for the whole call; the runtime passes `len` readable bytes.
    let (stream, bytes) = unsafe { (&mut *user.cast::<Stream<'_>>(), std::slice::from_raw_parts(text, len)) };
    let Ok(text) = std::str::from_utf8(bytes) else { return 0 };
    catch_unwind(AssertUnwindSafe(|| {
        stream.last.clear();
        stream.last.push_str(text);
        i32::from((stream.on_text)(text) == Flow::Stop)
    }))
    .unwrap_or(1)
}

/// A generator in the runtime.
pub struct LoadedGenerator {
    runtime: Runtime,
    handle: *mut c_void,
    version: String,
}

// A handle is used by one thread at a time (`generate` takes `&mut self`), and may move between threads.
unsafe impl Send for LoadedGenerator {}

impl Drop for LoadedGenerator {
    fn drop(&mut self) {
        // SAFETY: the handle came from `generator_new` and is not used again.
        unsafe { (self.runtime.inner.api.generator_free)(self.handle) };
    }
}

impl Generator for LoadedGenerator {
    fn version(&self) -> &str {
        &self.version
    }

    fn generate(
        &mut self,
        system: &str,
        user: &str,
        limits: &GenLimits,
        cancel: &dyn Fn() -> bool,
        on_text: &mut dyn FnMut(&str) -> Flow,
    ) -> Result<Generated, AiError> {
        let clamp = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        let capacity = limits.max_new_tokens.saturating_mul(64).saturating_add(4096).min(MAX_OUT_BYTES);
        let mut out = vec![0u8; capacity];
        let mut result = GenResult::default();
        let mut err = [0 as c_char; 512];
        let mut stream = Stream { on_text, last: String::new() };
        let cancel_ref: &dyn Fn() -> bool = cancel;
        // SAFETY: the handle is live; the texts and buffers are valid for the call; `cancel_ref` and `stream` outlive it.
        let code = unsafe {
            (self.runtime.inner.api.generate)(
                self.handle,
                system.as_ptr(),
                system.len(),
                user.as_ptr(),
                user.len(),
                clamp(limits.max_prompt_tokens),
                clamp(limits.max_new_tokens),
                Some(cancel_trampoline),
                std::ptr::from_ref(&cancel_ref).cast_mut().cast(),
                Some(text_trampoline),
                std::ptr::from_mut(&mut stream).cast(),
                out.as_mut_ptr(),
                out.len(),
                &mut result,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        if code != 0 {
            return Err(error_of(code, &err));
        }
        let text = if result.text_truncated == 0 {
            out.truncate(result.text_len);
            String::from_utf8(out).map_err(|_| AiError::Backend("the runtime wrote text that is not UTF-8".to_string()))?
        } else if stream.last.len() == result.text_len {
            stream.last
        } else {
            return Err(AiError::Backend(format!("the text of {} bytes did not fit the buffer of {capacity}", result.text_len)));
        };
        Ok(Generated { text, prompt_tokens: result.prompt_tokens as usize, new_tokens: result.new_tokens as usize, cut_short: result.cut_short != 0 })
    }
}

/// Kev in the runtime.
pub struct LoadedKev {
    runtime: Runtime,
    handle: *mut c_void,
    version: String,
}

// As for the generator.
unsafe impl Send for LoadedKev {}

impl Drop for LoadedKev {
    fn drop(&mut self) {
        // SAFETY: the handle came from `kev_new` and is not used again.
        unsafe { (self.runtime.inner.api.kev_free)(self.handle) };
    }
}

impl Classifier for LoadedKev {
    fn version(&self) -> &str {
        &self.version
    }

    fn ask(&mut self, text: &str, questions: &[&str], cancel: &dyn Fn() -> bool) -> Result<Vec<Option<f32>>, AiError> {
        let pointers: Vec<*const u8> = questions.iter().map(|q| q.as_ptr()).collect();
        let lens: Vec<usize> = questions.iter().map(|q| q.len()).collect();
        let mut out = vec![f32::NAN; questions.len()];
        let mut err = [0 as c_char; 512];
        let cancel_ref: &dyn Fn() -> bool = cancel;
        // SAFETY: the handle is live; every pointer is valid for its length for the call; `cancel_ref` outlives it.
        let code = unsafe {
            (self.runtime.inner.api.kev_ask)(
                self.handle,
                text.as_ptr(),
                text.len(),
                pointers.as_ptr(),
                lens.as_ptr(),
                questions.len(),
                Some(cancel_trampoline),
                std::ptr::from_ref(&cancel_ref).cast_mut().cast(),
                out.as_mut_ptr(),
                err.as_mut_ptr(),
                err.len(),
            )
        };
        if code != 0 {
            return Err(error_of(code, &err));
        }
        Ok(out.into_iter().map(|p| p.is_finite().then_some(p)).collect())
    }
}

#[cfg(test)]
#[path = "loader_test.rs"]
mod loader_test;
