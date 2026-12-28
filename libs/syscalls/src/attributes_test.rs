use std::os::unix::ffi::OsStrExt;

use super::*;

/// A call of this process itself, with these arguments.
fn asks(arguments: [u64; 6]) -> Asked {
    let mut asked = Asked::default();
    (asked.pid, asked.arguments) = (std::process::id(), arguments);
    asked
}

#[test]
fn a_path_is_read_to_its_end_also_when_the_memory_ends_with_it() {
    // SAFETY: a new piece of memory of two pages, of which the second is closed; it stays until the process ends.
    let page = usize::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).unwrap();
    // SAFETY: as above.
    let start = unsafe { libc::mmap(std::ptr::null_mut(), 2 * page, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0) }.cast::<u8>();
    // SAFETY: as above.
    assert_eq!(unsafe { libc::mprotect(start.add(page).cast(), page, libc::PROT_NONE) }, 0);
    for long in [1, 2, 255, 256, 257, 700, LONGEST - 1] {
        let name = vec![b'x'; long];
        // SAFETY: the name and the byte behind it end with the first page.
        let at = unsafe {
            let at = start.add(page - long - 1);
            std::ptr::copy_nonoverlapping(name.as_ptr(), at, long);
            at.add(long).write(0);
            at
        };
        assert_eq!(path_of(&asks([0; 6]), at as u64).unwrap().as_bytes(), name, "{long}");
    }
    // no byte that ends it before the memory does, no memory at all, and a path that is too long
    // SAFETY: the last byte of the first page.
    unsafe { start.add(page - 1).write(b'x') };
    let error = |from: u64| path_of(&asks([0; 6]), from).unwrap_err().raw_os_error();
    assert_eq!(error(start as u64 + page as u64 - 1), Some(libc::EFAULT));
    assert_eq!((error(16), error(u64::MAX)), (Some(libc::EFAULT), Some(libc::EFAULT)));
    let long = vec![b'x'; LONGEST + 1];
    assert_eq!(error(long.as_ptr() as u64), Some(libc::ENAMETOOLONG));
}

#[test]
fn a_file_is_judged_by_where_it_is_and_not_by_how_its_path_begins() {
    let bed = std::env::temp_dir().canonicalize().unwrap().join(format!("attributes-{}", std::process::id()));
    std::fs::create_dir_all(bed.join("own/deep")).unwrap();
    std::fs::create_dir_all(bed.join("own-not")).unwrap();
    std::fs::write(bed.join("own-not/file"), "").unwrap();
    std::os::unix::fs::symlink("../own-not/file", bed.join("own/way")).unwrap();
    let open = |path: &str, last: Last| opened(None, &CString::new(bed.join(path).as_os_str().as_bytes()).unwrap(), last).unwrap();
    let places = Places::of(vec![open("own", Last::Followed)]);
    let holds = |path: &str, last: Last| places.hold(&open(path, last)).unwrap();
    assert!(holds("own", Last::Followed) && holds("own/deep", Last::Followed) && holds("own/way", Last::Itself));
    assert!(!holds("own/way", Last::Followed) && !holds("own-not/file", Last::Followed) && !holds("own/..", Last::Followed));
    // the place is the folder, whatever its name is by now
    std::fs::rename(bed.join("own"), bed.join("later")).unwrap();
    assert!(holds("later/deep", Last::Followed));
    std::fs::create_dir(bed.join("own")).unwrap();
    assert!(!holds("own", Last::Followed));
    std::fs::remove_dir_all(&bed).unwrap();
}

#[test]
fn a_link_of_proc_is_not_followed() {
    let file = std::fs::File::open("/dev/null").unwrap();
    let name = CString::new(format!("/proc/self/fd/{}", file.as_raw_fd())).unwrap();
    assert_eq!(opened(None, &name, Last::Followed).unwrap_err().raw_os_error(), Some(libc::ELOOP));
}

#[test]
fn times_without_a_path_are_those_of_the_handle() {
    let of = |folder: i32, path: u64, flags: i32| of_times(&asks([u64::from(folder.cast_unsigned()), path, 0, u64::from(flags.cast_unsigned()), 0, 0]));
    let empty = c"".as_ptr() as u64;
    assert!(matches!(of(7, 0, 0), Ok(File::Open(7))));
    assert!(matches!(of(7, empty, libc::AT_EMPTY_PATH), Ok(File::Open(7))));
    assert!(matches!(of(7, empty, 0), Ok(File::At { folder: 7, last: Last::Followed, .. })));
    assert!(matches!(of(7, empty, libc::AT_SYMLINK_NOFOLLOW), Ok(File::At { last: Last::Itself, .. })));
    let error = |folder, path, flags| of(folder, path, flags).err().and_then(|error| error.raw_os_error());
    assert_eq!((error(libc::AT_FDCWD, 0, 0), error(7, 0, 1), error(7, empty, 1)), (Some(libc::EFAULT), Some(libc::EINVAL), Some(libc::EINVAL)));
}
