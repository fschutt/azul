use super::*;
use crate::scratch::Scratch;

#[test]
fn a_program_gets_the_checkout_and_signing_tools_get_what_they_name() {
    assert_eq!(parse("cargo build --release").needs, Needs::Checkout);
    assert_eq!(parse("codesign --sign - dist/App.app").needs, Needs::Named);
    assert_eq!(parse("@macos /usr/bin/xcrun stapler staple App.app").needs, Needs::Named);
    assert_eq!(parse("codesign -s - a && xcrun stapler staple a").needs, Needs::Named);
    // one other program on the line needs the checkout
    assert_eq!(parse("cargo build && codesign -s - a").needs, Needs::Checkout);
}

#[test]
fn a_step_can_say_itself_what_it_needs_and_gives_back() {
    let step = parse("@send=dist/,./app.entitlements @back=dist codesign -s - dist/App.app");
    assert_eq!(step.command, "codesign -s - dist/App.app");
    assert_eq!(
        step.needs,
        Needs::Only(vec!["dist".to_string(), "app.entitlements".to_string()])
    );
    assert_eq!(step.back, Back::Only(vec!["dist".to_string()]));
    let step = parse("@send=all @back=all xcrun simctl list");
    assert_eq!((step.needs, step.back), (Needs::Checkout, Back::All));
}

#[test]
fn the_word_that_says_where_a_step_runs_stays() {
    let step = parse("@macos @back=all ./tests --fast");
    assert_eq!(step.command, "@macos ./tests --fast");
    assert_eq!(step.back, Back::All);
}

#[test]
fn build_caches_stay_and_what_was_built_comes_back() {
    let back = Back::NotCaches;
    for stays in [
        "target/debug/deps/libx.rlib",
        "target/aarch64-apple-darwin/release/build/x/out/a.o",
        "sub/target/debug/incremental/x/y",
        "target/debug/.fingerprint/x/y",
        "web/node_modules/left-pad/index.js",
        ".cargo/registry/src/x/lib.rs",
    ] {
        assert!(!back.takes(stays), "{stays}");
    }
    for comes in [
        "target/release/app",
        "target/release/bundle/App.app/Contents/MacOS/app",
        "src/build/mod.rs",
        "deps/list.txt",
        "target",
        "build",
    ] {
        assert!(back.takes(comes), "{comes}");
    }
    assert!(Back::All.takes("target/debug/deps/libx.rlib"));
}

#[test]
fn naming_paths_brings_back_only_those() {
    let back = Back::parse("target/release/app,dist");
    assert!(back.takes("target/release/app"));
    assert!(back.takes("dist/a/b"));
    assert!(!back.takes("distance.txt"));
    assert!(!back.takes("target/release/app.d"));
    assert_eq!(Back::parse(&back.to_text()), back);
    assert_eq!(Back::parse(&Back::NotCaches.to_text()), Back::NotCaches);
}

#[test]
fn the_defaults_of_the_tools_are_said_once() {
    let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
    let cargo = defaults(["cargo"]);
    assert_eq!(cargo.variables, [pair("HOME", "/tmp"), pair("CARGO", "/usr/bin/cargo"), pair("CARGO_INCREMENTAL", "0")]);
    assert_eq!(cargo.flags, ["--stack-size", "33554432"]);
    let rustc = defaults(["rustc"]);
    assert_eq!(rustc.variables, [pair("HOME", "/tmp"), pair("RUSTC", "/rust/bin/rustc.wasm"), pair("RUSTC_SYSROOT", "/rust")]);
    // each setting once, whatever the order and the repeats
    let both = defaults(["rustc", "cargo", "rustc"]);
    assert_eq!(
        both.variables,
        [
            pair("HOME", "/tmp"),
            pair("RUSTC", "/rust/bin/rustc.wasm"),
            pair("RUSTC_SYSROOT", "/rust"),
            pair("CARGO", "/usr/bin/cargo"),
            pair("CARGO_INCREMENTAL", "0")
        ]
    );
    assert_eq!(both.flags, ["--stack-size", "33554432"]);
    assert_eq!(defaults(["diff", "grep"]), Defaults::default());
    assert_eq!(defaults([]), Defaults::default());
}

#[test]
fn ruby_loads_the_file_that_moves_it_to_the_folder_of_the_shell_and_gets_a_function_for_the_script() {
    let ruby = defaults(["ruby"]);
    assert_eq!(ruby.variables, [("RUBYOPT".to_string(), "-rrubygems -r/usr/local/lib/azci-cwd.rb".to_string())]);
    assert!(ruby.flags.is_empty());
    assert_eq!(ruby.shell, ["ruby() { command ruby -C \"$PWD\" \"$@\"; }"]);
    // each line once, with other tools next to it
    let more = defaults(["ruby", "cargo", "ruby"]);
    assert_eq!(more.shell.len(), 1);
    assert_eq!(more.flags, ["--stack-size", "33554432"]);
    assert!(defaults(["cargo", "rustc"]).shell.is_empty());
}

#[cfg(unix)]
#[test]
fn the_function_for_ruby_starts_the_program_in_the_folder_of_the_shell() {
    let top = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-profile-ruby-{}", std::process::id())));
    let (bin, work) = (top.join("bin"), top.join("work dir"));
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::create_dir_all(&work).unwrap();
    let stub = bin.join("ruby");
    crate::scratch::write_exe(&stub, "#!/bin/sh\necho \"$@\"\n").unwrap();
    let work = std::fs::canonicalize(&work).unwrap();
    let line = format!("{}\nruby -c a.rb", defaults(["ruby"]).shell.join("\n"));
    let path = format!("{}:{}", std::fs::canonicalize(&bin).unwrap().display(), std::env::var("PATH").unwrap_or_default());
    let out = std::process::Command::new("sh").args(["-c", &line]).current_dir(&work).env("PATH", path).env("PWD", &work).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim_end(), format!("-C {} -c a.rb", work.display()));
}

#[test]
fn git_starts_no_pager_in_a_guest() {
    assert_eq!(defaults(["git"]).variables, [("GIT_PAGER".to_string(), "cat".to_string())]);
}

#[test]
fn only_the_named_files_and_the_bundle_are_sent() {
    let top = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(format!("../../target/azci-profile-test-{}", std::process::id())));
    for file in ["App.app/Contents/Info.plist", "App.app/Contents/MacOS/app", "e.plist", "other"] {
        let path = top.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "x").unwrap();
    }
    let step = parse("codesign --sign - --entitlements=e.plist ./App.app/ ../outside /etc/hosts");
    assert_eq!(
        files(&step, &["other".to_string()], &top).unwrap(),
        ["App.app/Contents/Info.plist", "App.app/Contents/MacOS/app", "e.plist"]
    );
    let missing = parse("@send=nothing true");
    assert!(files(&missing, &[], &top).unwrap_err().contains("nothing"));
    let outside = parse("@send=../x true");
    assert!(files(&outside, &[], &top).is_err());
}
