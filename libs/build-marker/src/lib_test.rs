extern crate std;

use std::{env, fs, vec::Vec};

/// The test program itself is a build with marks. The text is put together from parts here, so that only the macro can have brought the whole of it.
#[test]
fn the_program_holds_the_mark_of_each_feature() {
    crate::weakened!("first-feature", "it-believes-everything");
    crate::weakened!("second-feature", "it-asks-nobody");
    let program = fs::read(env::current_exe().unwrap()).unwrap();
    for (feature, what) in [("first-feature", "it-believes-everything"), ("second-feature", "it-asks-nobody")] {
        let mark: Vec<u8> = [&b"AZLIN-BUILD"[..], b"-MARKER:", feature.as_bytes(), b":", what.as_bytes()].concat();
        assert!(program.windows(mark.len()).any(|here| here == mark), "{feature}");
    }
}
