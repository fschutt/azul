use std::collections::BTreeSet;

use super::{turned_on, Manifest};

const APP: &str = r#"
[package]
name = "app"            # the name of the package, not of a table
description = """
[features]
wrong = ["a text over lines is no table"] """

[features]
default = ["window"]
window = ["dep:image", "core/std"]
cloud = [
    "network", # a comment with a "text"
    "net?/tls",
]
network = []
left = []

[dependencies]
core = { path = "../core", package = "azul-core", default-features = false, features = ["xml", 'svg'] }
serde.workspace = true
image = "0.25"

[target.'cfg(target_os = "linux")'.dependencies.net]
package = "azul-net"
features = ["dns"]

[dev-dependencies]
core = { package = "azul-core", features = ["test-hooks"] }

[[bin]]
name = "app-tray"
required-features = ["left"]
"#;

const CORE: &str = "[package]\nname = \"azul-core\"\n[features]\nstd = [\"alloc\"]\nalloc = []\nxml = []\nsvg = []\ntest-hooks = []\nbare = []\n";

fn names(on: &BTreeSet<(String, String)>, package: &str) -> Vec<String> {
    on.iter().filter(|(of, _)| of == package).map(|(_, feature)| feature.clone()).collect()
}

#[test]
fn a_manifest_says_its_features_and_what_it_uses() {
    let app = Manifest::parse(APP);
    assert_eq!(app.package, "app");
    assert_eq!(app.features.keys().collect::<Vec<_>>(), ["cloud", "default", "left", "network", "window"]);
    assert_eq!(app.features["cloud"], ["network", "net?/tls"]);
    assert_eq!(app.uses["core"].package, "azul-core");
    assert_eq!(app.uses["core"].features, ["xml", "svg", "test-hooks"], "of both tables");
    assert_eq!((app.uses["net"].package.as_str(), app.uses["net"].features.as_slice()), ("azul-net", ["dns".to_string()].as_slice()));
    assert_eq!(app.uses["serde"].package, "serde");
    assert!(app.uses["image"].features.is_empty(), "a version is no feature");
}

#[test]
fn a_feature_is_on_by_default_by_another_package_or_by_a_name_in_a_script() {
    let all = [Manifest::parse(APP), Manifest::parse(CORE)];
    let on = turned_on(&all, |_| false);
    assert_eq!(names(&on, "app"), ["default", "window"], "a target that needs `left` does not turn it on");
    assert_eq!(names(&on, "azul-core"), ["alloc", "std", "svg", "test-hooks", "xml"], "`bare` is left");
    assert_eq!(names(&on, "azul-net"), ["dns"]);

    let on = turned_on(&all, |name| name == "cloud");
    assert_eq!(names(&on, "app"), ["cloud", "default", "network", "window"]);
    assert_eq!(names(&on, "azul-net"), ["dns", "tls"], "by the name of the package, not by the one in the code");
}
