use std::{
    ffi::{c_char, c_void, CString},
    path::PathBuf,
};

use crate::{
    ffi::*,
    testmodel::{tiny_gguf, tiny_kev_gguf, tiny_tokenizer_json},
};

/// Files of a test, written once and named by the process and the test.
struct Files {
    dir: PathBuf,
}

impl Files {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("azul-localai-candle-ffi-{}-{test}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("model.gguf"), tiny_gguf(11)).unwrap();
        std::fs::write(dir.join("kev.gguf"), tiny_kev_gguf(3, 1.0)).unwrap();
        std::fs::write(dir.join("tokenizer.json"), tiny_tokenizer_json()).unwrap();
        Self { dir }
    }

    fn path(&self, name: &str) -> CString {
        CString::new(self.dir.join(name).to_str().unwrap()).unwrap()
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        for name in ["model.gguf", "kev.gguf", "tokenizer.json"] {
            let _ = std::fs::remove_file(self.dir.join(name));
        }
        let _ = std::fs::remove_dir(&self.dir);
    }
}

fn message(buf: &[c_char]) -> String {
    let bytes: Vec<u8> = buf.iter().take_while(|&&c| c != 0).map(|&c| c as u8).collect();
    String::from_utf8(bytes).unwrap()
}

fn new_generator(f: &Files) -> *mut AzlGenerator {
    let version = CString::new("tiny").unwrap();
    let mut g = std::ptr::null_mut();
    let mut err = [0 as c_char; 256];
    let code = unsafe { azl_generator_new(f.path("model.gguf").as_ptr(), f.path("tokenizer.json").as_ptr(), version.as_ptr(), &mut g, err.as_mut_ptr(), err.len()) };
    assert_eq!(code, AZL_OK, "{}", message(&err));
    assert!(!g.is_null());
    g
}

fn generate(g: *mut AzlGenerator, cap: usize, cancel: Option<&i32>, on_text: Option<unsafe extern "C" fn(*const u8, usize, *mut c_void) -> i32>, user: *mut c_void) -> (i32, Vec<u8>, AzlGenResult, String) {
    let (system, text) = ("s", "hello there");
    let mut out = vec![0u8; cap];
    let mut result = AzlGenResult::default();
    let mut err = [0 as c_char; 128];
    let (cancel_fn, cancel_user) = cancel_args(cancel);
    let code = unsafe { azl_generate(g, system.as_ptr(), system.len(), text.as_ptr(), text.len(), 1000, 12, cancel_fn, cancel_user, on_text, user, out.as_mut_ptr(), cap, &mut result, err.as_mut_ptr(), err.len()) };
    let written = result.text_len.min(cap);
    out.truncate(written);
    (code, out, result, message(&err))
}

/// A cancel function that reads the `i32` its user pointer points to.
unsafe extern "C" fn read_flag(user: *mut c_void) -> i32 {
    *user.cast::<i32>()
}

type CancelFn = Option<unsafe extern "C" fn(*mut c_void) -> i32>;

fn cancel_args(flag: Option<&i32>) -> (CancelFn, *mut c_void) {
    match flag {
        Some(f) => (Some(read_flag), std::ptr::from_ref(f).cast_mut().cast()),
        None => (None, std::ptr::null_mut()),
    }
}

unsafe extern "C" fn count_and_stop(_text: *const u8, _len: usize, user: *mut c_void) -> i32 {
    *user.cast::<usize>() += 1;
    1
}

unsafe extern "C" fn count_and_go(_text: *const u8, _len: usize, user: *mut c_void) -> i32 {
    *user.cast::<usize>() += 1;
    0
}

#[test]
fn the_surface_has_a_version_and_knows_the_cpu() {
    assert_eq!(azl_abi_version(), ABI_VERSION);
    assert_eq!(azl_cpu_ok(), i32::from(cpu_ok()));
}

#[test]
fn a_generation_round_trips_and_is_repeatable() {
    let f = Files::new("generate");
    let g = new_generator(&f);
    let mut calls = 0usize;
    let (code, text, result, err) = generate(g, 4096, None, Some(count_and_go), (&mut calls as *mut usize).cast());
    assert_eq!(code, AZL_OK, "{err}");
    assert!(result.new_tokens >= 1 && result.new_tokens <= 12, "{result:?}");
    assert!(result.prompt_tokens > 5);
    assert_eq!(result.text_len, text.len());
    assert_eq!(result.text_truncated, 0);
    assert!(std::str::from_utf8(&text).is_ok());
    assert!(calls >= 1, "the callback was called as the text grew");
    let (_, again, _, _) = generate(g, 4096, None, None, std::ptr::null_mut());
    assert_eq!(text, again, "greedy decoding: the same text");
    unsafe { azl_generator_free(g) };
}

#[test]
fn a_small_buffer_cuts_the_text_at_a_character_boundary() {
    let f = Files::new("small");
    let g = new_generator(&f);
    let (_, full, result, _) = generate(g, 4096, None, None, std::ptr::null_mut());
    assert!(full.len() > 2, "the tiny model writes something");
    let (code, cut, cut_result, _) = generate(g, 2, None, None, std::ptr::null_mut());
    assert_eq!(code, AZL_OK);
    assert_eq!(cut_result.text_len, result.text_len, "the length is the whole text's");
    assert_eq!(cut_result.text_truncated, 1);
    assert!(cut.len() <= 2 && std::str::from_utf8(&cut).is_ok());
    assert!(full.starts_with(&cut));
    unsafe { azl_generator_free(g) };
}

#[test]
fn the_callback_and_the_cancel_flag_stop_a_generation() {
    let f = Files::new("stop");
    let g = new_generator(&f);
    let mut calls = 0usize;
    let (code, _, result, err) = generate(g, 4096, None, Some(count_and_stop), (&mut calls as *mut usize).cast());
    assert_eq!(code, AZL_OK, "{err}");
    assert_eq!(calls, 1, "stopped after the first text");
    assert_eq!(result.cut_short, 1);
    let flag: i32 = 1;
    let (code, _, _, _) = generate(g, 4096, Some(&flag), None, std::ptr::null_mut());
    assert_eq!(code, AZL_CANCELLED);
    unsafe { azl_generator_free(g) };
}

#[test]
fn bad_arguments_and_missing_files_are_codes_with_a_sentence() {
    let f = Files::new("bad");
    let mut err = [0 as c_char; 256];
    let version = CString::new("v").unwrap();
    // a null out pointer
    let code = unsafe { azl_generator_new(f.path("model.gguf").as_ptr(), f.path("tokenizer.json").as_ptr(), version.as_ptr(), std::ptr::null_mut(), err.as_mut_ptr(), err.len()) };
    assert_eq!(code, AZL_BAD_ARGUMENT);
    // a missing model file
    let mut g = std::ptr::null_mut();
    let missing = CString::new("/nonexistent/model.gguf").unwrap();
    let code = unsafe { azl_generator_new(missing.as_ptr(), f.path("tokenizer.json").as_ptr(), version.as_ptr(), &mut g, err.as_mut_ptr(), err.len()) };
    assert_eq!(code, AZL_BACKEND);
    assert!(g.is_null());
    assert!(message(&err).contains("nonexistent"), "{}", message(&err));
    // the sentence is cut to the buffer and stays NUL-terminated
    let mut tiny = [0x7f as c_char; 8];
    let code = unsafe { azl_generator_new(missing.as_ptr(), f.path("tokenizer.json").as_ptr(), version.as_ptr(), &mut g, tiny.as_mut_ptr(), tiny.len()) };
    assert_eq!(code, AZL_BACKEND);
    assert_eq!(message(&tiny).len(), 7);
    // no error buffer at all is fine
    let code = unsafe { azl_generator_new(missing.as_ptr(), f.path("tokenizer.json").as_ptr(), version.as_ptr(), &mut g, std::ptr::null_mut(), 0) };
    assert_eq!(code, AZL_BACKEND);
    // a null handle, a text that is not UTF-8
    let (code, _, _, _) = generate(std::ptr::null_mut(), 16, None, None, std::ptr::null_mut());
    assert_eq!(code, AZL_BAD_ARGUMENT);
    let g = new_generator(&f);
    let bad = [0xffu8, 0xfe];
    let mut result = AzlGenResult::default();
    let code = unsafe { azl_generate(g, bad.as_ptr(), bad.len(), b"x".as_ptr(), 1, 100, 4, None, std::ptr::null_mut(), None, std::ptr::null_mut(), std::ptr::null_mut(), 0, &mut result, err.as_mut_ptr(), err.len()) };
    assert_eq!(code, AZL_BAD_ARGUMENT);
    // a prompt longer than the limit is too large
    let long = "x".repeat(500);
    let code = unsafe { azl_generate(g, b"s".as_ptr(), 1, long.as_ptr(), long.len(), 10, 4, None, std::ptr::null_mut(), None, std::ptr::null_mut(), std::ptr::null_mut(), 0, &mut result, err.as_mut_ptr(), err.len()) };
    assert_eq!(code, AZL_TOO_LARGE, "{}", message(&err));
    unsafe {
        azl_generator_free(g);
        azl_generator_free(std::ptr::null_mut());
    }
}

fn new_kev(f: &Files, file: &str) -> (i32, *mut AzlKev, String) {
    let version = CString::new("tiny").unwrap();
    let mut k = std::ptr::null_mut();
    let mut err = [0 as c_char; 256];
    let code = unsafe { azl_kev_new(f.path(file).as_ptr(), f.path("tokenizer.json").as_ptr(), version.as_ptr(), &mut k, err.as_mut_ptr(), err.len()) };
    (code, k, message(&err))
}

fn ask(k: *mut AzlKev, text: &str, questions: &[&str], cancel: Option<&i32>) -> (i32, Vec<f32>) {
    let pointers: Vec<*const u8> = questions.iter().map(|q| q.as_ptr()).collect();
    let lens: Vec<usize> = questions.iter().map(|q| q.len()).collect();
    let mut out = vec![0f32; questions.len()];
    let mut err = [0 as c_char; 128];
    let (cancel_fn, cancel_user) = cancel_args(cancel);
    let code = unsafe { azl_kev_ask(k, text.as_ptr(), text.len(), pointers.as_ptr(), lens.as_ptr(), questions.len(), cancel_fn, cancel_user, out.as_mut_ptr(), err.as_mut_ptr(), err.len()) };
    (code, out)
}

#[test]
fn kev_answers_through_the_surface_as_it_does_directly() {
    let f = Files::new("kev");
    let (code, k, err) = new_kev(&f, "kev.gguf");
    assert_eq!(code, AZL_OK, "{err}");
    let questions = ["is this a greeting?", "is this a bill?"];
    let (code, p) = ask(k, "hello there", &questions, None);
    assert_eq!(code, AZL_OK);
    assert!(p.iter().all(|x| *x > 0.0 && *x < 1.0), "{p:?}");
    // the same model asked directly
    use azul_localai::ask::Classifier;
    let mut direct = crate::kev_model::CandleKev::load(&f.dir.join("kev.gguf"), &f.dir.join("tokenizer.json"), "d").unwrap();
    let expected = direct.ask("hello there", &questions, &|| false).unwrap();
    for (a, b) in p.iter().zip(expected) {
        assert_eq!(*a, b.unwrap());
    }
    // no questions is fine, a cancel flag stops the pass
    let (code, p) = ask(k, "hello", &[], None);
    assert_eq!((code, p.len()), (AZL_OK, 0));
    let flag: i32 = 1;
    assert_eq!(ask(k, "hello", &questions, Some(&flag)).0, AZL_CANCELLED);
    // a null handle and a null output
    assert_eq!(ask(std::ptr::null_mut(), "x", &questions, None).0, AZL_BAD_ARGUMENT);
    unsafe {
        azl_kev_free(k);
        azl_kev_free(std::ptr::null_mut());
    }
}

#[test]
fn a_file_that_is_not_kev_is_refused_with_a_sentence() {
    let f = Files::new("notkev");
    let (code, k, err) = new_kev(&f, "model.gguf");
    assert_eq!(code, AZL_BACKEND);
    assert!(k.is_null());
    assert!(err.contains("kev."), "{err}");
}
