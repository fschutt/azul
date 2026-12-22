use super::*;
use crate::scratch::Scratch;

fn words(line: &str) -> Vec<String> {
    line.split_whitespace().map(str::to_string).collect()
}

#[test]
fn a_compile_wants_what_it_took_the_last_time_or_a_guess_from_its_sources() {
    let base = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-compile-room-{}", std::process::id())));
    fs::create_dir_all(base.join("src/deep")).unwrap();
    fs::write(base.join("src/lib.rs"), vec![b' '; 2 << 20]).unwrap();
    fs::write(base.join("src/deep/more.rs"), vec![b' '; 1 << 20]).unwrap();
    fs::write(base.join("src/picture.png"), vec![0u8; 5 << 20]).unwrap();
    let args = words(&format!("rustc --crate-name azul_layout --test --emit=dep-info,metadata -C opt-level=0 {}", base.join("src/lib.rs").display()));
    assert_eq!(sources(&args), 3 << 20);
    let note = note_of(&base, &args).unwrap();
    assert_eq!(note, base.join("memory/azul_layout-test"));
    assert_eq!(wanted(Some(&note), sources(&args)), 3 * FOR_EACH_BYTE);
    fs::create_dir_all(note.parent().unwrap()).unwrap();
    fs::write(&note, "6000").unwrap();
    assert_eq!(wanted(Some(&note), 1), 6600);
    assert_eq!(wanted(None, 1), LEAST_MB);
    // a build and an optimised one take other amounts, and a name that is no name gets no file
    assert_eq!(note_of(&base, &words("rustc --crate-name a --emit=dep-info,link -C opt-level=3 x.rs")).unwrap(), base.join("memory/a-link-fast"));
    assert!(note_of(&base, &words("rustc --crate-name ../../x x.rs")).is_none() && note_of(&base, &words("rustc -vV")).is_none());
}
