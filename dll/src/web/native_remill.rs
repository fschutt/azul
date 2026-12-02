//! Safe Rust wrapper around `dll/src/web/cpp/azul_remill.cpp` (`web-transpiler-static` feature).
//!
//! Serializes all FFI calls behind a process-wide `Mutex` because LLVM's `TargetRegistry` and LLD's
//! static state are not thread-safe.

#![cfg(feature = "web-transpiler-static")]

use std::{
    ffi::{c_char, c_int, CStr, CString},
    sync::Mutex,
};

extern "C" {
    fn az_remill_lift(
        arch_name: *const c_char,
        os_name: *const c_char,
        address: u64,
        bytes: *const u8,
        bytes_len: usize,
        ir_out: *mut *mut c_char,
        ir_len_out: *mut usize,
        err_out: *mut *mut c_char,
    ) -> c_int;

    fn az_remill_lift_batch(
        arch_name: *const c_char,
        os_name: *const c_char,
        addresses: *const u64,
        bytes_ptrs: *const *const u8,
        bytes_lens: *const usize,
        item_count: usize,
        extra_data: *const c_char,
        ir_outs: *mut *mut *mut c_char,
        ir_lens_out: *mut *mut usize,
        err_out: *mut *mut c_char,
    ) -> c_int;

    fn az_remill_compile_to_wasm32_obj(
        ir_strs: *const *const c_char,
        ir_lens: *const usize,
        ir_count: usize,
        obj_out: *mut *mut u8,
        obj_len_out: *mut usize,
        err_out: *mut *mut c_char,
    ) -> c_int;

    fn az_remill_wasm_link(
        objs: *const *const u8,
        obj_lens: *const usize,
        obj_count: usize,
        exports: *const *const c_char,
        export_count: usize,
        import_memory: c_int,
        import_table: c_int,
        initial_memory_bytes: u32,
        wasm_out: *mut *mut u8,
        wasm_len_out: *mut usize,
        err_out: *mut *mut c_char,
    ) -> c_int;

    fn az_remill_free(ptr: *mut c_char);
    fn az_remill_free_buf(ptr: *mut u8);
}

/// Anchor static references so `-Wl,-dead_strip` retains wrapper symbols from `libazul_remill_wrapper.a`.
#[used]
static ANCHOR_LIFT: unsafe extern "C" fn(
    *const c_char,
    *const c_char,
    u64,
    *const u8,
    usize,
    *mut *mut c_char,
    *mut usize,
    *mut *mut c_char,
) -> c_int = az_remill_lift;
#[used]
static ANCHOR_LIFT_BATCH: unsafe extern "C" fn(
    *const c_char,
    *const c_char,
    *const u64,
    *const *const u8,
    *const usize,
    usize,
    *const c_char,
    *mut *mut *mut c_char,
    *mut *mut usize,
    *mut *mut c_char,
) -> c_int = az_remill_lift_batch;
#[used]
static ANCHOR_COMPILE: unsafe extern "C" fn(
    *const *const c_char,
    *const usize,
    usize,
    *mut *mut u8,
    *mut usize,
    *mut *mut c_char,
) -> c_int = az_remill_compile_to_wasm32_obj;
#[used]
static ANCHOR_LINK: unsafe extern "C" fn(
    *const *const u8,
    *const usize,
    usize,
    *const *const c_char,
    usize,
    c_int,
    c_int,
    u32,
    *mut *mut u8,
    *mut usize,
    *mut *mut c_char,
) -> c_int = az_remill_wasm_link;
#[used]
static ANCHOR_FREE: unsafe extern "C" fn(*mut c_char) = az_remill_free;
#[used]
static ANCHOR_FREE_BUF: unsafe extern "C" fn(*mut u8) = az_remill_free_buf;

/// Serializes all FFI calls because LLVM `TargetRegistry` and LLD `CommandLine` globals are not thread-safe.
static FFI_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug)]
pub struct NativeRemillError {
    pub stage: &'static str,
    pub code: i32,
    pub message: String,
}

impl std::fmt::Display for NativeRemillError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "[{}] rc={}: {}", self.stage, self.code, self.message)
    }
}
impl std::error::Error for NativeRemillError {}

/// Lifts machine code bytes to LLVM IR text (`arch_name`/`os_name` match `remill-lift-17`, e.g. `"aarch64"`, `"macos"`).
pub fn lift(
    arch_name: &str,
    os_name: &str,
    address: u64,
    bytes: &[u8],
) -> Result<String, NativeRemillError> {
    let _guard = FFI_LOCK.lock().unwrap();
    let arch_c = CString::new(arch_name).map_err(|_| NativeRemillError {
        stage: "lift",
        code: -1,
        message: "arch_name contains NUL byte".into(),
    })?;
    let os_c = CString::new(os_name).map_err(|_| NativeRemillError {
        stage: "lift",
        code: -1,
        message: "os_name contains NUL byte".into(),
    })?;
    let mut ir_ptr: *mut c_char = std::ptr::null_mut();
    let mut ir_len: usize = 0;
    let mut err_ptr: *mut c_char = std::ptr::null_mut();
    let rc = unsafe {
        az_remill_lift(
            arch_c.as_ptr(),
            os_c.as_ptr(),
            address,
            bytes.as_ptr(),
            bytes.len(),
            &mut ir_ptr,
            &mut ir_len,
            &mut err_ptr,
        )
    };
    if rc != 0 {
        let message = unsafe { take_c_string(err_ptr) };
        return Err(NativeRemillError {
            stage: "lift",
            code: rc as i32,
            message,
        });
    }
    let ir = unsafe { take_c_string_with_len(ir_ptr, ir_len) };
    Ok(ir)
}

/// Lifts a batch of `(address, bytes)` items in one call, amortizing `LoadArchSemantics` (~30 ms -> ~5 ms/fn)
/// and returning one LLVM IR module per item (`@sub_<hex>` plus external `bl` declarations).
pub fn lift_batch(
    arch_name: &str,
    os_name: &str,
    items: &[(u64, &[u8])],
    extra_data: &str,
) -> Result<Vec<String>, NativeRemillError> {
    let _guard = FFI_LOCK.lock().unwrap();
    if items.is_empty() {
        return Err(NativeRemillError {
            stage: "lift_batch",
            code: -1,
            message: "empty items".into(),
        });
    }
    let arch_c = CString::new(arch_name).map_err(|_| NativeRemillError {
        stage: "lift_batch",
        code: -1,
        message: "arch_name contains NUL byte".into(),
    })?;
    let os_c = CString::new(os_name).map_err(|_| NativeRemillError {
        stage: "lift_batch",
        code: -1,
        message: "os_name contains NUL byte".into(),
    })?;
    let extra_c = CString::new(extra_data).map_err(|_| NativeRemillError {
        stage: "lift_batch",
        code: -1,
        message: "extra_data contains NUL byte".into(),
    })?;
    let addresses: Vec<u64> = items.iter().map(|(addr, _)| *addr).collect();
    let bytes_ptrs: Vec<*const u8> = items.iter().map(|(_, b)| b.as_ptr()).collect();
    let bytes_lens: Vec<usize> = items.iter().map(|(_, b)| b.len()).collect();
    let mut ir_arr: *mut *mut c_char = std::ptr::null_mut();
    let mut len_arr: *mut usize = std::ptr::null_mut();
    let mut err_ptr: *mut c_char = std::ptr::null_mut();
    let rc = unsafe {
        az_remill_lift_batch(
            arch_c.as_ptr(),
            os_c.as_ptr(),
            addresses.as_ptr(),
            bytes_ptrs.as_ptr(),
            bytes_lens.as_ptr(),
            items.len(),
            extra_c.as_ptr(),
            &mut ir_arr,
            &mut len_arr,
            &mut err_ptr,
        )
    };
    if rc != 0 {
        let message = unsafe { take_c_string(err_ptr) };
        return Err(NativeRemillError {
            stage: "lift_batch",
            code: rc as i32,
            message,
        });
    }
    // Take ownership of the per-item IR strings + their length array,
    // then release the outer pointer arrays.
    let mut out: Vec<String> = Vec::with_capacity(items.len());
    for i in 0..items.len() {
        let ptr = unsafe { *ir_arr.add(i) };
        let len = unsafe { *len_arr.add(i) };
        out.push(unsafe { take_c_string_with_len(ptr, len) });
    }
    unsafe {
        az_remill_free_buf(ir_arr as *mut u8);
        az_remill_free_buf(len_arr as *mut u8);
    }
    Ok(out)
}

/// Links multiple LLVM IR modules via `llvm::Linker` (avoiding text-concatenation redefinition conflicts
/// such as `__remill_function_return`) and compiles to a `wasm32` object via `opt -O2` + `llc`.
pub fn compile_to_wasm32_obj(ir_texts: &[&str]) -> Result<Vec<u8>, NativeRemillError> {
    let _guard = FFI_LOCK.lock().unwrap();
    if ir_texts.is_empty() {
        return Err(NativeRemillError {
            stage: "compile",
            code: -1,
            message: "empty ir_texts".into(),
        });
    }
    let ir_cs: Vec<CString> = ir_texts
        .iter()
        .map(|s| {
            CString::new(*s).map_err(|_| NativeRemillError {
                stage: "compile",
                code: -1,
                message: "IR text contains NUL byte".into(),
            })
        })
        .collect::<Result<_, _>>()?;
    let ir_ptrs: Vec<*const c_char> = ir_cs.iter().map(|c| c.as_ptr()).collect();
    let ir_lens: Vec<usize> = ir_texts.iter().map(|s| s.len()).collect();
    let mut obj_ptr: *mut u8 = std::ptr::null_mut();
    let mut obj_len: usize = 0;
    let mut err_ptr: *mut c_char = std::ptr::null_mut();
    let rc = unsafe {
        az_remill_compile_to_wasm32_obj(
            ir_ptrs.as_ptr(),
            ir_lens.as_ptr(),
            ir_texts.len(),
            &mut obj_ptr,
            &mut obj_len,
            &mut err_ptr,
        )
    };
    if rc != 0 {
        let message = unsafe { take_c_string(err_ptr) };
        return Err(NativeRemillError {
            stage: "compile",
            code: rc as i32,
            message,
        });
    }
    Ok(unsafe { take_byte_buf(obj_ptr, obj_len) })
}

/// Link wasm32 .o objects into a final .wasm via in-process lld::wasm.
pub fn wasm_link(
    objs: &[Vec<u8>],
    exports: &[String],
    import_memory: bool,
    import_table: bool,
    initial_memory_bytes: u32,
) -> Result<Vec<u8>, NativeRemillError> {
    let _guard = FFI_LOCK.lock().unwrap();
    let obj_ptrs: Vec<*const u8> = objs.iter().map(|o| o.as_ptr()).collect();
    let obj_lens: Vec<usize> = objs.iter().map(|o| o.len()).collect();
    // CString needs to outlive the *const c_char pointers it produces.
    let export_cs: Vec<CString> = exports
        .iter()
        .map(|s| CString::new(s.as_str()).expect("export name has NUL"))
        .collect();
    let export_ptrs: Vec<*const c_char> = export_cs.iter().map(|s| s.as_ptr()).collect();
    let mut wasm_ptr: *mut u8 = std::ptr::null_mut();
    let mut wasm_len: usize = 0;
    let mut err_ptr: *mut c_char = std::ptr::null_mut();
    let rc = unsafe {
        az_remill_wasm_link(
            obj_ptrs.as_ptr(),
            obj_lens.as_ptr(),
            objs.len(),
            export_ptrs.as_ptr(),
            exports.len(),
            import_memory as c_int,
            import_table as c_int,
            initial_memory_bytes,
            &mut wasm_ptr,
            &mut wasm_len,
            &mut err_ptr,
        )
    };
    if rc != 0 {
        let message = unsafe { take_c_string(err_ptr) };
        return Err(NativeRemillError {
            stage: "wasm_link",
            code: rc as i32,
            message,
        });
    }
    Ok(unsafe { take_byte_buf(wasm_ptr, wasm_len) })
}

unsafe fn take_c_string(ptr: *mut c_char) -> String {
    if ptr.is_null() {
        return String::new();
    }
    let s = CStr::from_ptr(ptr).to_string_lossy().into_owned();
    az_remill_free(ptr);
    s
}

unsafe fn take_c_string_with_len(ptr: *mut c_char, len: usize) -> String {
    if ptr.is_null() || len == 0 {
        if !ptr.is_null() {
            az_remill_free(ptr);
        }
        return String::new();
    }
    let slice = std::slice::from_raw_parts(ptr as *const u8, len);
    let s = String::from_utf8_lossy(slice).into_owned();
    az_remill_free(ptr);
    s
}

unsafe fn take_byte_buf(ptr: *mut u8, len: usize) -> Vec<u8> {
    if ptr.is_null() || len == 0 {
        if !ptr.is_null() {
            az_remill_free_buf(ptr);
        }
        return Vec::new();
    }
    let slice = std::slice::from_raw_parts(ptr, len);
    let v = slice.to_vec();
    az_remill_free_buf(ptr);
    v
}
