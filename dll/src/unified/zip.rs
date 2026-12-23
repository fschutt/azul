//! Unified `Zip` handle. See [`crate::unified`].

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
use core::ffi::c_void;

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
use azul_css::{AzString, U8Vec};

#[cfg(az_desktop)]
pub use crate::desktop::extra::zip::*;

/// wasm stub of the desktop `Zip` handle (no compressor on wasm).
/// Identical `#[repr(C)]` layout to the real type -- the C-ABI transmutes
/// between the two.
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
#[repr(C)]
#[derive(Debug)]
pub struct Zip {
    pub ptr: *mut c_void,
    pub run_destructor: bool,
}

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
impl Clone for Zip {
    fn clone(&self) -> Self {
        Zip {
            ptr: self.ptr,
            run_destructor: false,
        }
    }
}

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
impl Default for Zip {
    fn default() -> Self {
        Zip {
            ptr: core::ptr::null_mut(),
            run_destructor: false,
        }
    }
}

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
impl Drop for Zip {
    fn drop(&mut self) {}
}

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
impl Zip {
    /// No ZIP backend on wasm: always an invalid handle.
    pub fn new() -> Zip {
        Zip::default()
    }
    /// No ZIP backend on wasm: always an invalid handle.
    pub fn from_bytes(_bytes: U8Vec) -> Zip {
        Zip::default()
    }
    /// No ZIP backend on wasm: always an invalid handle.
    pub fn from_bytes_with_limits(
        _bytes: U8Vec,
        _max_file_size: u64,
        _max_total_size: u64,
        _max_entries: u64,
    ) -> Zip {
        Zip::default()
    }
    /// No ZIP backend on wasm (and no filesystem): always an invalid handle.
    pub fn from_file(_path: AzString) -> Zip {
        Zip::default()
    }
    pub fn is_valid(&self) -> bool {
        false
    }
    pub fn add_file(&mut self, _path: AzString, _data: U8Vec) {}
    pub fn add_directory(&mut self, _path: AzString) {}
    pub fn remove(&mut self, _path: AzString) {}
    pub fn contains(&self, _path: AzString) -> bool {
        false
    }
    pub fn file_count(&self) -> usize {
        0
    }
    pub fn file_path(&self, _index: usize) -> AzString {
        AzString::from_const_str("")
    }
    pub fn file_data(&self, _index: usize) -> U8Vec {
        U8Vec::from_vec(Vec::new())
    }
    pub fn file_is_directory(&self, _index: usize) -> bool {
        false
    }
    pub fn get_file(&self, _path: AzString) -> U8Vec {
        U8Vec::from_vec(Vec::new())
    }
    pub fn to_bytes(&self) -> U8Vec {
        U8Vec::from_vec(Vec::new())
    }
    pub fn to_bytes_with_level(&self, _level: u8) -> U8Vec {
        U8Vec::from_vec(Vec::new())
    }
    pub fn to_file(&self, _path: AzString) -> bool {
        false
    }
}
