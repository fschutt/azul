use alloc::{string::String, vec::Vec};

use super::path_in;

fn path(folder: &str, name: &str) -> Option<String> {
    let folder = folder.encode_utf16().collect::<Vec<u16>>();
    let path = path_in(&folder, name)?;
    let (zero, path) = path.split_last().expect("a path has an end");
    assert_eq!(*zero, 0);
    Some(String::from_utf16(path).expect("the letters that went in"))
}

#[test]
fn a_library_of_windows_is_asked_for_with_its_folder() {
    assert_eq!(path(r"C:\Windows\System32", "dxgi.dll").as_deref(), Some(r"C:\Windows\System32\dxgi.dll"));
    assert_eq!(path(r"D:\", "User32.DLL").as_deref(), Some(r"D:\User32.DLL"));
    assert_eq!(path(r"C:\Windows\System32", "vulkan-1.dll").as_deref(), Some(r"C:\Windows\System32\vulkan-1.dll"));
}

/// Each of these would lead out of the folder, or is a file of another kind.
#[test]
fn a_name_that_leads_elsewhere_is_refused() {
    for name in ["", ".dll", "dxgi", "dxgi.exe", r"..\evil.dll", "../evil.dll", r"C:evil.dll", r"\\server\share\x.dll", "a b.dll", "d\u{fc}.dll", "x.dll\0"] {
        assert_eq!(path(r"C:\Windows\System32", name), None, "{name:?}");
    }
}

/// A file with the name of a library beside the test program: Windows takes its own.
#[cfg(windows)]
#[test]
fn a_file_beside_the_program_is_not_the_library_of_windows() {
    extern "system" {
        fn GetModuleFileNameW(module: *mut core::ffi::c_void, buffer: *mut u16, size: u32) -> u32;
    }
    let beside = std::env::current_exe().expect("the test program").with_file_name("version.dll");
    let planted = std::fs::write(&beside, b"no library");
    let loaded = super::load("version.dll").expect("every Windows has it");
    let mut name = [0_u16; 512];
    // SAFETY: a module that is loaded, the buffer and its size.
    let length = unsafe { GetModuleFileNameW(loaded.as_ptr(), name.as_mut_ptr(), 512) } as usize;
    let name = String::from_utf16_lossy(&name[..length]).to_lowercase();
    if planted.is_ok() {
        std::fs::remove_file(&beside).expect("the file of this test");
    }
    assert!(name.ends_with(r"\system32\version.dll"), "{name}");
    assert_eq!(super::load("no-such-library-of-azul.dll"), Err(super::NotLoaded::Refused(126)));
}
