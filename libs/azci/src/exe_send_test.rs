use super::*;
use crate::scratch::Scratch;

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_string).collect()
}

#[test]
fn the_words_after_the_program_are_the_programs() {
    let wanted = parse(&words("--node win --with data --var A=b=c --timeout 5m -- target/x.exe --node other -- y")).unwrap();
    assert_eq!((wanted.node.as_str(), wanted.seconds), ("win", 300));
    assert_eq!(wanted.variables, [("A".to_string(), "b=c".to_string())]);
    assert_eq!(wanted.program, Path::new("target/x.exe"));
    assert_eq!(wanted.words, ["--node", "other", "--", "y"]);
    for bad in ["", "--node", "--node win", "--node win --", "-- x.exe", "--node win --secret A -- x.exe", "--var A --node win -- x"] {
        assert!(parse(&words(bad)).is_err(), "{bad:?}");
    }
}

#[test]
fn only_files_below_this_folder_go_along() {
    let path = std::env::temp_dir().join(format!("azci-exe-send-{}", std::process::id()));
    fs::create_dir_all(path.join("data/deep")).unwrap();
    let folder = Scratch::new(path);
    fs::write(folder.join("data/a"), "1").unwrap();
    fs::write(folder.join("data/deep/b"), "2").unwrap();
    let with = |names: &[&str]| files_with(&folder, &names.iter().map(|name| name.to_string()).collect::<Vec<_>>());
    assert_eq!(with(&["data/", "./data/a"]).unwrap(), ["data/a", "data/deep/b"]);
    for bad in ["..", "../x", "/etc/passwd", "gone", ""] {
        assert!(with(&[bad]).is_err(), "{bad:?}");
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("/etc", folder.join("data/link")).unwrap();
        assert!(with(&["data"]).unwrap_err().contains("link"));
    }
}
