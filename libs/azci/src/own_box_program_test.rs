use super::*;
use crate::scratch::Scratch;

fn folder(name: &str) -> Scratch {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-box-program-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    Scratch::new(folder)
}

/// A program for this processor, with `tail` behind its header.
fn program(tail: &str) -> Vec<u8> {
    let mut bytes = b"\x7fELF\x02\x01".to_vec();
    bytes.resize(20, 0);
    bytes[18] = if cfg!(target_arch = "x86_64") { 0x3e } else { 0xb7 };
    bytes.extend_from_slice(tail.as_bytes());
    bytes
}

fn opened(path: &Path) -> Original {
    Original { path: path.to_path_buf(), file: fs::File::open(path).unwrap() }
}

/// The file in the home of a user can become another one at any moment, and the signature beside it stays. What is judged, asked for its version and put into
/// its place are the bytes of the copy.
#[test]
fn the_copy_is_judged_and_not_the_file_that_it_was_made_from() {
    let bed = folder("judged");
    let (from, place) = (bed.join("azci"), bed.join("lib/azci"));
    fs::write(&from, program("good")).unwrap();
    let original = opened(&from);
    let (copy, what) = RootsCopy::beside(&place, &original).unwrap();
    // another program lies there now
    fs::remove_file(&from).unwrap();
    fs::write(&from, program("evil")).unwrap();
    let asked = std::cell::RefCell::new(Vec::new());
    let mode = |path: &Path| {
        #[cfg(unix)]
        return std::os::unix::fs::PermissionsExt::mode(&fs::metadata(path).unwrap().permissions()) & 0o777;
        #[cfg(not(unix))]
        return path.as_os_str().len() as u32;
    };
    let signature = |original: &Path, program: &Program| {
        asked.borrow_mut().push((original.to_path_buf(), fs::read(&program.file).unwrap(), mode(&program.file)));
        Signature::Good
    };
    let version = |copy: &Path| {
        asked.borrow_mut().push((copy.to_path_buf(), fs::read(copy).unwrap(), mode(copy)));
        Ok("1.2.3".to_string())
    };
    let said = copy.judged(&original, &what, Unsigned::Refused, None, &Questions { signature: &signature, version: &version }).unwrap();
    assert_eq!(said, format!("{}: azci 1.2.3, sha384 {}, signed by the release key", from.display(), digest(&copy.at).unwrap().unwrap()));
    let asked = asked.into_inner();
    assert_eq!((asked[0].0.as_path(), asked[0].1.as_slice(), asked[1].0.as_path(), asked[1].1.as_slice()), (from.as_path(), program("good").as_slice(), copy.at.as_path(), program("good").as_slice()));
    // whoever asks it opens it for that long, and until somebody is named nobody but root can read or start it
    #[cfg(unix)]
    assert_eq!((asked[0].2, asked[1].2), (0o600, 0o600));
    let (ada, lists) = (Access::Named(own_box_access::Named { users: [(1000, own_box_access::May::Start)].into(), ..Default::default() }), own_box_access::tests::Table::default());
    copy.open_to(&ada, &lists).unwrap();
    copy.put(&place).unwrap();
    assert_eq!((fs::read(&place).unwrap(), own_box_access::of(&place, &lists)), (program("good"), Ok(ada)));
    #[cfg(unix)]
    assert_eq!(mode(&place), 0o750);
    assert_eq!(fs::read_dir(bed.join("lib")).unwrap().count(), 1);
}

#[test]
fn what_is_refused_leaves_nothing_behind() {
    let bed = folder("refused");
    let (from, place) = (bed.join("azci"), bed.join("lib/azci"));
    // a file that is no program is not even judged: its text could be one that only root can read
    fs::write(&from, "root:$6$secret:19000:0:99999:7:::\n").unwrap();
    let why = RootsCopy::beside(&place, &opened(&from)).unwrap_err();
    assert!(why.contains(&from.display().to_string()) && !why.contains("secret"), "{why}");
    assert!(!bed.join("lib").exists());
    fs::write(&from, program("own")).unwrap();
    let original = opened(&from);
    let (copy, what) = RootsCopy::beside(&place, &original).unwrap();
    let ask = Questions { signature: &|_, _| Signature::NotShown("no release has it".to_string()), version: &|_| panic!("it was started") };
    let why = copy.judged(&original, &what, Unsigned::Refused, Some("ab"), &ask).unwrap_err();
    assert!(why.contains(&copy.sha384) && why.contains("no release has it"), "{why}");
    drop(copy);
    assert!(!bed.join("lib").exists());
}

/// Another build could overlook a wall in the plan of a box that it does not know.
#[test]
fn the_copy_makes_the_boxes_of_the_same_build_only() {
    let bed = folder("maker");
    let (own, copy) = (bed.join("azci"), bed.join("copy"));
    fs::write(&own, program("one")).unwrap();
    assert_eq!(maker(&own, &copy), Ok(Maker::Itself));
    fs::write(&copy, program("one")).unwrap();
    assert_eq!((maker(&own, &copy), maker(&copy, &copy)), (Ok(Maker::TheCopy), Ok(Maker::Itself)));
    for other in ["two", "one more", ""] {
        fs::write(&copy, program(other)).unwrap();
        assert_eq!(maker(&own, &copy), Ok(Maker::ItselfBesideAnother), "{other}");
    }
}
