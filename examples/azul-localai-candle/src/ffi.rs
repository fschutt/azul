//! The C surface of the cdylib `libazul_localai_candle`: what an app loads after the person turned the on-device AI on.
//!
//! The surface is small and flat on purpose, so that it can stay stable while the inside changes. It has no global state: a handle is
//! a model, the caller owns it and frees it, and a handle is used by one thread at a time. No call writes to a "last error": every call
//! that can fail takes a buffer for the sentence of the error. Nothing here unwinds into the caller: a panic is caught and becomes
//! [`AZL_PANIC`].
//!
//! ```c
//! uint32_t azl_abi_version(void);          // 1
//! int32_t  azl_cpu_ok(void);               // 1 when this CPU can run this build
//!
//! int32_t azl_generator_new(const char *gguf, const char *tokenizer_json, const char *version,
//!                           AzlGenerator **out, char *err, size_t err_cap);
//! int32_t azl_generate(AzlGenerator *g, const uint8_t *system, size_t system_len, const uint8_t *user, size_t user_len,
//!                      uint32_t max_prompt_tokens, uint32_t max_new_tokens,
//!                      int32_t (*cancel)(void *user), void *cancel_user,
//!                      int32_t (*on_text)(const uint8_t *text, size_t len, void *user), void *on_text_user,
//!                      uint8_t *out_text, size_t out_cap, AzlGenResult *result, char *err, size_t err_cap);
//! void    azl_generator_free(AzlGenerator *g);
//!
//! int32_t azl_kev_new(const char *gguf, const char *tokenizer_json, const char *version, AzlKev **out, char *err, size_t err_cap);
//! int32_t azl_kev_ask(AzlKev *k, const uint8_t *text, size_t text_len, const uint8_t *const *questions, const size_t *question_lens,
//!                     size_t n_questions, int32_t (*cancel)(void *user), void *cancel_user, float *out_p, char *err, size_t err_cap);
//! void    azl_kev_free(AzlKev *k);
//! ```
//!
//! Texts are UTF-8 with a length (a mail may hold a NUL); paths and the version are NUL-terminated. `cancel` is called between steps
//! (between layers for Kev, between prefill chunks and tokens for a generation) and returns non-zero to stop the call; a flag set by
//! another thread is one line in it. `on_text` gets the whole text written so far and returns non-zero to stop. `out_p` takes one float per question: the
//! chance of "yes", or NaN for a question that got no answer.

use std::{
    ffi::{c_char, c_void, CStr},
    panic::{catch_unwind, AssertUnwindSafe},
    path::Path,
};

use azul_localai::ask::{AiError, Classifier, Flow, GenLimits, Generator};

use crate::{
    generator::{CandleGenerator, GeneratorConfig},
    kev_model::CandleKev,
};

/// The version of this surface. It changes only when a function changes its meaning.
pub const ABI_VERSION: u32 = 1;

/// Done.
pub const AZL_OK: i32 = 0;
/// A pointer was null where it must not be, or a text was not UTF-8.
pub const AZL_BAD_ARGUMENT: i32 = 1;
/// No model is loaded or can be.
pub const AZL_NO_MODEL: i32 = 2;
/// The caller's `cancel` (or `on_text`) said stop before the end.
pub const AZL_CANCELLED: i32 = 3;
/// The input is larger than the model takes.
pub const AZL_TOO_LARGE: i32 = 4;
/// The runtime failed; the error buffer says why.
pub const AZL_BACKEND: i32 = 5;
/// A bug: the runtime panicked inside the call (caught here).
pub const AZL_PANIC: i32 = 6;
/// This CPU cannot run this build (the x86 build needs AVX2, FMA, BMI2 and F16C).
pub const AZL_CPU: i32 = 7;

/// A generator handle.
pub struct AzlGenerator(CandleGenerator);

/// A Kev handle.
pub struct AzlKev(CandleKev);

/// What a generation wrote, besides the text.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AzlGenResult {
    /// Bytes of the whole text (more than `out_cap` when it did not fit).
    pub text_len: usize,
    pub prompt_tokens: u32,
    pub new_tokens: u32,
    /// 1 when it stopped at the token limit or because the caller said stop, 0 when the model finished.
    pub cut_short: i32,
    /// 1 when the text was longer than the buffer and was cut (at a character boundary).
    pub text_truncated: i32,
}

/// Whether this CPU can run this build. On x86-64 the build uses AVX2 code paths chosen at compile time (`-C target-cpu=x86-64-v3`).
#[must_use]
pub fn cpu_ok() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        std::arch::is_x86_feature_detected!("avx2")
            && std::arch::is_x86_feature_detected!("fma")
            && std::arch::is_x86_feature_detected!("bmi1")
            && std::arch::is_x86_feature_detected!("bmi2")
            && std::arch::is_x86_feature_detected!("f16c")
            && std::arch::is_x86_feature_detected!("lzcnt")
            && std::arch::is_x86_feature_detected!("movbe")
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        true
    }
}

/// The version of this surface.
#[no_mangle]
pub extern "C" fn azl_abi_version() -> u32 {
    ABI_VERSION
}

/// 1 when this CPU can run this build, 0 when not. Ask before loading a model.
#[no_mangle]
pub extern "C" fn azl_cpu_ok() -> i32 {
    i32::from(cpu_ok())
}

/// Writes `msg` into the caller's buffer as a NUL-terminated string, cut at a character boundary.
///
/// # Safety
///
/// `err` is null or points to `cap` writable bytes.
unsafe fn write_error(err: *mut c_char, cap: usize, msg: &str) {
    if err.is_null() || cap == 0 {
        return;
    }
    let mut n = msg.len().min(cap - 1);
    while !msg.is_char_boundary(n) {
        n -= 1;
    }
    std::ptr::copy_nonoverlapping(msg.as_ptr(), err.cast::<u8>(), n);
    *err.add(n) = 0;
}

/// The text of `len` bytes at `ptr` (null with length 0 is the empty text).
///
/// # Safety
///
/// `ptr` is null or points to `len` readable bytes that live as long as `'a`.
unsafe fn text_arg<'a>(ptr: *const u8, len: usize) -> Result<&'a str, String> {
    if ptr.is_null() {
        return if len == 0 { Ok("") } else { Err("a text is null but has a length".to_string()) };
    }
    std::str::from_utf8(std::slice::from_raw_parts(ptr, len)).map_err(|_| "a text is not UTF-8".to_string())
}

/// The NUL-terminated string at `ptr`.
///
/// # Safety
///
/// `ptr` is null or points to a NUL-terminated string that lives as long as `'a`.
unsafe fn path_arg<'a>(ptr: *const c_char) -> Result<&'a str, String> {
    if ptr.is_null() {
        return Err("a path is null".to_string());
    }
    CStr::from_ptr(ptr).to_str().map_err(|_| "a path is not UTF-8".to_string())
}

fn code_of(e: &AiError) -> i32 {
    match e {
        AiError::NoModel => AZL_NO_MODEL,
        AiError::Cancelled => AZL_CANCELLED,
        AiError::TooLarge(_) => AZL_TOO_LARGE,
        // the library cannot produce it (the app says it when it finds no library), a code is needed all the same
        AiError::Backend(_) | AiError::RuntimeMissing { .. } => AZL_BACKEND,
    }
}

fn sentence_of(e: &AiError) -> String {
    match e {
        AiError::Backend(s) => s.clone(),
        AiError::TooLarge(n) => format!("too large: {} (asked {}, limit {})", n.key, n.asked, n.used),
        other => other.key().to_string(),
    }
}

/// Runs `body`, catching a panic; `body` returns the code and may write into the error buffer itself.
///
/// # Safety
///
/// `err` is null or points to `cap` writable bytes.
unsafe fn guarded(err: *mut c_char, cap: usize, body: impl FnOnce() -> Result<(), (i32, String)>) -> i32 {
    match catch_unwind(AssertUnwindSafe(body)) {
        Ok(Ok(())) => AZL_OK,
        Ok(Err((code, msg))) => {
            write_error(err, cap, &msg);
            code
        }
        Err(_) => {
            write_error(err, cap, "internal error: the runtime panicked");
            AZL_PANIC
        }
    }
}

/// The callback of the caller that says whether to stop.
type CancelFn = Option<unsafe extern "C" fn(*mut c_void) -> i32>;

fn cancelled(cancel: CancelFn, user: *mut c_void) -> bool {
    match cancel {
        // SAFETY: the caller promises the function and its `user` pointer are valid for the length of the call.
        Some(f) => unsafe { f(user) != 0 },
        None => false,
    }
}

fn check_cpu() -> Result<(), (i32, String)> {
    if cpu_ok() {
        Ok(())
    } else {
        Err((AZL_CPU, "this CPU lacks AVX2, FMA, BMI2 or F16C, which this build needs".to_string()))
    }
}

/// Loads a Qwen3 GGUF file and its tokenizer as a generator.
///
/// # Safety
///
/// The strings are NUL-terminated, `out` points to a pointer, `err` is null or points to `err_cap` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn azl_generator_new(
    gguf: *const c_char,
    tokenizer_json: *const c_char,
    version: *const c_char,
    out: *mut *mut AzlGenerator,
    err: *mut c_char,
    err_cap: usize,
) -> i32 {
    guarded(err, err_cap, || {
        if out.is_null() {
            return Err((AZL_BAD_ARGUMENT, "out is null".to_string()));
        }
        *out = std::ptr::null_mut();
        check_cpu()?;
        let (gguf, tok, version) = (path_arg(gguf), path_arg(tokenizer_json), path_arg(version));
        let (Ok(gguf), Ok(tok), Ok(version)) = (gguf, tok, version) else { return Err((AZL_BAD_ARGUMENT, "a path or the version is null or not UTF-8".to_string())) };
        let g = CandleGenerator::load(Path::new(gguf), Path::new(tok), version, GeneratorConfig::default()).map_err(|e| (code_of(&e), sentence_of(&e)))?;
        *out = Box::into_raw(Box::new(AzlGenerator(g)));
        Ok(())
    })
}

/// Frees a generator. Null is fine.
///
/// # Safety
///
/// `g` is null or a handle from [`azl_generator_new`] that is not used again.
#[no_mangle]
pub unsafe extern "C" fn azl_generator_free(g: *mut AzlGenerator) {
    if !g.is_null() {
        drop(catch_unwind(AssertUnwindSafe(|| drop(Box::from_raw(g)))));
    }
}

/// Writes the answer to `user` under `system`, greedily.
///
/// # Safety
///
/// `g` is a live handle used by one thread. The texts point to their lengths of readable bytes. `cancel` is null or a function that
/// may be called with `cancel_user` for the length of the call. `on_text` is null or a function that may be called with the text so far. `out_text` is null or has `out_cap`
/// writable bytes. `result` is null or writable. `err` is null or has `err_cap` writable bytes.
// the C surface is flat on purpose: a call takes what it needs and nothing is hidden in a struct the caller must fill in
#[allow(clippy::too_many_arguments)]
#[no_mangle]
pub unsafe extern "C" fn azl_generate(
    g: *mut AzlGenerator,
    system: *const u8,
    system_len: usize,
    user: *const u8,
    user_len: usize,
    max_prompt_tokens: u32,
    max_new_tokens: u32,
    cancel: CancelFn,
    cancel_user: *mut c_void,
    on_text: Option<unsafe extern "C" fn(*const u8, usize, *mut c_void) -> i32>,
    on_text_user: *mut c_void,
    out_text: *mut u8,
    out_cap: usize,
    result: *mut AzlGenResult,
    err: *mut c_char,
    err_cap: usize,
) -> i32 {
    guarded(err, err_cap, || {
        let Some(g) = g.as_mut() else { return Err((AZL_BAD_ARGUMENT, "the generator is null".to_string())) };
        let (system, user) = (text_arg(system, system_len), text_arg(user, user_len));
        let (Ok(system), Ok(user)) = (system, user) else { return Err((AZL_BAD_ARGUMENT, "a text is null with a length, or not UTF-8".to_string())) };
        let limits = GenLimits { max_prompt_tokens: max_prompt_tokens as usize, max_new_tokens: max_new_tokens as usize };
        let mut stream = |text: &str| -> Flow {
            match on_text {
                Some(f) if f(text.as_ptr(), text.len(), on_text_user) != 0 => Flow::Stop,
                _ => Flow::Continue,
            }
        };
        let written = g.0.generate(system, user, &limits, &|| cancelled(cancel, cancel_user), &mut stream).map_err(|e| (code_of(&e), sentence_of(&e)))?;
        let mut keep = written.text.len().min(if out_text.is_null() { 0 } else { out_cap });
        while !written.text.is_char_boundary(keep) {
            keep -= 1;
        }
        if keep > 0 {
            std::ptr::copy_nonoverlapping(written.text.as_ptr(), out_text, keep);
        }
        if let Some(r) = result.as_mut() {
            *r = AzlGenResult {
                text_len: written.text.len(),
                prompt_tokens: written.prompt_tokens as u32,
                new_tokens: written.new_tokens as u32,
                cut_short: i32::from(written.cut_short),
                text_truncated: i32::from(keep < written.text.len()),
            };
        }
        Ok(())
    })
}

/// Loads a Kev GGUF file and its tokenizer as a classifier.
///
/// # Safety
///
/// As [`azl_generator_new`].
#[no_mangle]
pub unsafe extern "C" fn azl_kev_new(
    gguf: *const c_char,
    tokenizer_json: *const c_char,
    version: *const c_char,
    out: *mut *mut AzlKev,
    err: *mut c_char,
    err_cap: usize,
) -> i32 {
    guarded(err, err_cap, || {
        if out.is_null() {
            return Err((AZL_BAD_ARGUMENT, "out is null".to_string()));
        }
        *out = std::ptr::null_mut();
        check_cpu()?;
        let (gguf, tok, version) = (path_arg(gguf), path_arg(tokenizer_json), path_arg(version));
        let (Ok(gguf), Ok(tok), Ok(version)) = (gguf, tok, version) else { return Err((AZL_BAD_ARGUMENT, "a path or the version is null or not UTF-8".to_string())) };
        let k = CandleKev::load(Path::new(gguf), Path::new(tok), version).map_err(|e| (code_of(&e), sentence_of(&e)))?;
        *out = Box::into_raw(Box::new(AzlKev(k)));
        Ok(())
    })
}

/// Frees a Kev handle. Null is fine.
///
/// # Safety
///
/// `k` is null or a handle from [`azl_kev_new`] that is not used again.
#[no_mangle]
pub unsafe extern "C" fn azl_kev_free(k: *mut AzlKev) {
    if !k.is_null() {
        drop(catch_unwind(AssertUnwindSafe(|| drop(Box::from_raw(k)))));
    }
}

/// The chance of "yes" for each of `n_questions` questions about `text`, one pass.
///
/// # Safety
///
/// `k` is a live handle used by one thread. `text` has `text_len` readable bytes. `questions` and `question_lens` are arrays of
/// `n_questions` pointers and lengths. `out_p` has room for `n_questions` floats. `cancel` is null or a function that may be called with
/// `cancel_user` for the length of the call.
#[allow(clippy::too_many_arguments)]
#[no_mangle]
pub unsafe extern "C" fn azl_kev_ask(
    k: *mut AzlKev,
    text: *const u8,
    text_len: usize,
    questions: *const *const u8,
    question_lens: *const usize,
    n_questions: usize,
    cancel: CancelFn,
    cancel_user: *mut c_void,
    out_p: *mut f32,
    err: *mut c_char,
    err_cap: usize,
) -> i32 {
    guarded(err, err_cap, || {
        let Some(k) = k.as_mut() else { return Err((AZL_BAD_ARGUMENT, "the classifier is null".to_string())) };
        if out_p.is_null() || (n_questions > 0 && (questions.is_null() || question_lens.is_null())) {
            return Err((AZL_BAD_ARGUMENT, "a question array or the output is null".to_string()));
        }
        let text = text_arg(text, text_len).map_err(|e| (AZL_BAD_ARGUMENT, e))?;
        let mut asked: Vec<&str> = Vec::with_capacity(n_questions);
        for i in 0..n_questions {
            asked.push(text_arg(*questions.add(i), *question_lens.add(i)).map_err(|e| (AZL_BAD_ARGUMENT, e))?);
        }
        let answers = k.0.ask(text, &asked, &|| cancelled(cancel, cancel_user)).map_err(|e| (code_of(&e), sentence_of(&e)))?;
        for (i, a) in answers.iter().enumerate().take(n_questions) {
            *out_p.add(i) = a.unwrap_or(f32::NAN);
        }
        Ok(())
    })
}

#[cfg(test)]
#[path = "ffi_test.rs"]
mod ffi_test;
