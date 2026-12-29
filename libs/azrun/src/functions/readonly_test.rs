use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::*;
use crate::testkit::Scratch;

/// Every way to change a file through its open handle, which is the way the engine takes for a file that a program has open.
#[cfg(unix)]
#[test]
fn an_open_file_cannot_be_changed_either() {
    let tasks = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().unwrap();
    let dir = Scratch::new("readonly");
    std::fs::write(dir.path().join("a.php"), "<?php").unwrap();
    let host: Inner = Arc::new(virtual_fs::host_fs::FileSystem::new(tasks.handle().clone(), dir.path()).unwrap());
    let folder = ReadOnly::new(host);
    let path = Path::new("/a.php");
    tasks.block_on(async {
        let mut file = folder.new_open_options().read(true).open(path).unwrap();
        assert_eq!(file.unlink(), Err(FsError::PermissionDenied));
        assert_eq!(file.set_len(0), Err(FsError::PermissionDenied));
        assert_eq!(file.set_times(Some(0), Some(0)), Err(FsError::PermissionDenied));
        assert_eq!(file.set_mode(0o777), Err(FsError::PermissionDenied));
        assert!(file.write_all(b"x").await.is_err());
        let mut text = String::new();
        file.read_to_string(&mut text).await.unwrap();
        assert_eq!(text, "<?php");
        assert!(folder.rename(path, Path::new("/b.php")).await.is_err());
    });
    assert!(folder.remove_file(path).is_err() && folder.remove_dir(Path::new("/")).is_err() && folder.create_dir(Path::new("/d")).is_err());
    assert!(folder.hard_link(path, Path::new("/b.php")).is_err() && folder.create_symlink(path, Path::new("/b.php")).is_err());
    for open in [folder.new_open_options().write(true).open(path), folder.new_open_options().append(true).open(path), folder.new_open_options().read(true).truncate(true).open(path), folder.new_open_options().create(true).write(true).open(Path::new("/n"))] {
        assert!(matches!(open, Err(FsError::PermissionDenied)));
    }
    assert_eq!(std::fs::read_to_string(dir.path().join("a.php")).unwrap(), "<?php");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}
