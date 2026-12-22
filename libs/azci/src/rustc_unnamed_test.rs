use super::*;
use crate::scratch::Scratch;

struct Bed {
    top: Scratch,
    env: Vec<(String, String)>,
    items: Vec<Item>,
}

impl Bed {
    /// A package of a checkout with a build script that ran, and one source.
    fn new(name: &str) -> Bed {
        let top = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-tests/unnamed-{name}-{}-{}", std::process::id(), crate::clock::now_ns()));
        for folder in ["pkg/src", "pkg/target/debug", "build/pkg/1/out", "build/pkg/1/run", "cargo"] {
            fs::create_dir_all(top.join(folder)).unwrap();
        }
        let top = Scratch::new(top.canonicalize().unwrap());
        fs::write(top.join("pkg/src/lib.rs"), "pub fn a() {}\n").unwrap();
        fs::write(top.join("pkg/words.txt"), "one").unwrap();
        fs::write(top.join("build/pkg/1/run/stdout"), "").unwrap();
        let env = [("CARGO_MANIFEST_DIR", "pkg"), ("OUT_DIR", "build/pkg/1/out")].map(|(name, path)| (name.to_string(), top.join(path).display().to_string())).to_vec();
        Bed { top, env, items: Vec::new() }
    }

    fn says(&self, line: &str) {
        fs::write(self.top.join("build/pkg/1/run/stdout"), format!("noise\n{line}\n")).unwrap();
    }

    fn key(&self) -> Result<String, String> {
        let root = self.top.display().to_string();
        let cargo = self.top.join("cargo").display().to_string();
        let mapper = Mapper::new(&[("root", &root)]);
        text(&Asked { env: &self.env, items: &self.items, root: &root, cargo_home: &cargo, mapper: &mapper, sources: &[self.top.join("pkg/src/lib.rs")] })
    }

    fn set(&mut self, name: &str, value: &str) {
        self.env.retain(|(there, _)| there != name);
        self.env.push((name.to_string(), value.to_string()));
    }
}

#[test]
fn a_file_of_the_package_is_in_the_key_when_a_macro_or_a_build_script_can_read_it() {
    let mut bed = Bed::new("package");
    let before = bed.key().unwrap();
    assert!(before.contains("package words.txt") && !before.contains(&bed.top.display().to_string()), "{before}");
    fs::write(bed.top.join("pkg/words.txt"), "two").unwrap();
    assert_ne!(bed.key().unwrap(), before);
    // what a build made is no source
    let before = bed.key().unwrap();
    fs::write(bed.top.join("pkg/target/debug/x"), "x").unwrap();
    assert_eq!(bed.key().unwrap(), before);
    // no build script and no macro: rustc named everything
    bed.env.retain(|(name, _)| name != "OUT_DIR");
    assert_eq!(bed.key().unwrap(), "");
    bed.items = super::super::items_of(&["--extern".to_string(), "derive=/x/libderive-1.so".to_string()]).unwrap();
    assert!(bed.key().unwrap().contains("package words.txt"));
    bed.items = super::super::items_of(&["--extern".to_string(), "other=/x/libother-1.rlib".to_string()]).unwrap();
    assert_eq!(bed.key().unwrap(), "");
}

#[test]
fn what_the_build_script_named_is_in_the_key_also_outside_of_the_package() {
    let mut bed = Bed::new("named");
    fs::write(bed.top.join("shared.txt"), "one").unwrap();
    for prefix in ["cargo:", "cargo::"] {
        bed.says(&format!("{prefix}rerun-if-changed=../shared.txt"));
        let before = bed.key().unwrap();
        fs::write(bed.top.join("shared.txt"), "two").unwrap();
        let after = bed.key().unwrap();
        assert_ne!(after, before);
        fs::remove_file(bed.top.join("shared.txt")).unwrap();
        assert!(bed.key().unwrap().contains("absent"));
        fs::write(bed.top.join("shared.txt"), "one").unwrap();
    }
    fs::create_dir_all(bed.top.join("data/deep")).unwrap();
    bed.says("cargo:rerun-if-changed=../data");
    let before = bed.key().unwrap();
    fs::write(bed.top.join("data/deep/x"), "1").unwrap();
    assert_ne!(bed.key().unwrap(), before);
    bed.says("cargo:rerun-if-env-changed=FLAVOUR");
    let before = bed.key().unwrap();
    bed.set("FLAVOUR", "mild");
    assert_ne!(bed.key().unwrap(), before);
    bed.says("cargo:rerun-if-env-changed=API_TOKEN");
    assert!(bed.key().unwrap_err().contains("API_TOKEN"));
    // the script ran and its output is nowhere: nothing is known
    fs::remove_file(bed.top.join("build/pkg/1/run/stdout")).unwrap();
    assert!(bed.key().unwrap_err().contains("build script"));
    fs::write(bed.top.join("build/pkg/1/output"), "").unwrap();
    assert!(bed.key().is_ok(), "an earlier cargo has it there");
}

#[test]
fn a_crate_of_the_registry_counts_only_what_can_change() {
    let mut bed = Bed::new("registry");
    let package = bed.top.join("cargo/registry/src/x-1.0.0");
    fs::create_dir_all(&package).unwrap();
    bed.set("CARGO_MANIFEST_DIR", &package.display().to_string());
    bed.says("cargo:rerun-if-changed=build.rs");
    assert_eq!(bed.key().unwrap(), "");
    bed.says("cargo:rerun-if-env-changed=FLAVOUR");
    assert_eq!(bed.key().unwrap(), "script-env FLAVOUR=unset\n");
}

#[test]
fn a_source_that_links_a_static_library_is_never_kept_and_the_libraries_of_another_one_count() {
    let mut bed = Bed::new("static");
    let source = bed.top.join("pkg/src/lib.rs");
    for text in ["#[link(name = \"x\", kind = \"static\")]", "#[cfg_attr(unix, link(name = \"x\", kind=\"static:+whole-archive\"))]", "#[link(kind\n = \"raw-dylib\", name = \"x\")]"] {
        fs::write(&source, format!("{text}\nextern \"C\" {{}}\n")).unwrap();
        assert!(bed.key().unwrap_err().contains("static library"), "{text}");
    }
    fs::write(&source, "#[link(name = \"m\")]\nextern \"C\" {}\n").unwrap();
    let native = bed.top.join("build/pkg/1/out");
    fs::write(native.join("libm.a"), "one").unwrap();
    bed.items = super::super::items_of(&["-L".to_string(), format!("native={}", native.display())]).unwrap();
    let before = bed.key().unwrap();
    fs::write(native.join("libm.a"), "two").unwrap();
    assert_ne!(bed.key().unwrap(), before);
}
