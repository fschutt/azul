use super::*;
use crate::{catalog::CATALOG, testdir::TestDir};

#[test]
fn the_sample_has_one_model_installed_one_half_way_and_the_rest_absent() {
    let dir = TestDir::new("sample-states");
    install(dir.path()).unwrap();
    let store = ModelStore::at(dir.path());
    for spec in CATALOG {
        let status = store.status(spec);
        match spec.id {
            INSTALLED => assert_eq!(status, Status::Installed { bytes: spec.total_bytes() }, "{}", spec.id),
            PARTIAL => {
                let half = spec.files.first().map_or(0, |f| f.bytes / 2);
                assert_eq!(status, Status::Partial { bytes: half }, "{}", spec.id);
            }
            _ => assert_eq!(status, Status::Absent, "{}", spec.id),
        }
    }
}

#[test]
fn a_model_that_has_files_is_left_as_it_is() {
    let dir = TestDir::new("sample-keeps");
    let store = ModelStore::at(dir.path());
    let spec = find(INSTALLED).unwrap();
    let first = spec.files.first().unwrap();
    let path = store.dir(spec).join(format!("{}.partial", first.name));
    hole(&path, 7).unwrap();
    install(dir.path()).unwrap();
    assert_eq!(store.status(spec), Status::Partial { bytes: 7 });
    assert_eq!(fs::metadata(&path).unwrap().len(), 7);
}

#[test]
fn the_sample_is_made_again_without_harm() {
    let dir = TestDir::new("sample-twice");
    install(dir.path()).unwrap();
    install(dir.path()).unwrap();
    let store = ModelStore::at(dir.path());
    let spec = find(INSTALLED).unwrap();
    assert_eq!(store.status(spec), Status::Installed { bytes: spec.total_bytes() });
}
