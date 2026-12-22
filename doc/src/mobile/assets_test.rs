use super::*;

/// `build-android.sh` compiles every Java file it finds: a helper that is missing here breaks each
/// app that is built outside the checkout, and only there.
#[test]
fn every_java_helper_is_embedded() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../scripts/android");
    let mut seen = 0;
    for entry in std::fs::read_dir(folder).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        if name.ends_with(".java") {
            seen += 1;
            let path = format!("scripts/android/{name}");
            assert!(ASSETS.iter().any(|(rel, _, _)| *rel == path), "{path}");
        }
    }
    assert!(seen > 20, "{seen}");
}
