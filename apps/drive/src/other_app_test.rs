use azul_storage::testing::TempDir;

use super::*;

/// S0048: AzDrive runs out of the Downloads folder, and a page has put a file with the name AzTerm beside it.
#[test]
fn a_file_beside_azdrive_in_the_downloads_folder_is_not_started() {
    let home = TempDir::new("other-app");
    let (downloads, installed) = (home.path().join("Downloads"), home.path().join("apps"));
    let file = format!("AzTerm{}", std::env::consts::EXE_SUFFIX);
    for folder in [&downloads.join("azdrive"), &downloads, &installed] {
        std::fs::create_dir_all(folder).unwrap();
        std::fs::write(folder.join(&file), b"program").unwrap();
    }
    let me = |folder: &Path| folder.join("AzDrive");
    assert_eq!(OtherApp::AzTerm.beside(&me(&downloads), Some(&downloads)), None);
    assert_eq!(OtherApp::AzTerm.beside(&me(&downloads.join("azdrive")), Some(&downloads)), None);
    assert_eq!(OtherApp::AzTerm.beside(&me(&installed), Some(&downloads)), Some(installed.join(&file)));
    assert_eq!(OtherApp::AzTerm.beside(&me(&installed), None), Some(installed.join(&file)));
    assert_eq!(OtherApp::AzWorkspace.beside(&me(&installed), None), None, "no such file");
}

/// The same in another folder that a browser saves to: the file carries the system's mark. Linux has none.
#[test]
fn a_file_beside_azdrive_that_came_from_the_internet_is_not_started() {
    let folder = TempDir::new("other-app-mark");
    let program = folder.path().join(format!("AzTerm{}", std::env::consts::EXE_SUFFIX));
    std::fs::write(&program, b"program").unwrap();
    if matches!(quarantine::mark(&program, 1_780_000_000), Ok(true)) {
        assert_eq!(OtherApp::AzTerm.beside(&folder.path().join("AzDrive"), None), None);
    }
}
