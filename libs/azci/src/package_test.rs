use super::*;
use crate::scratch::Scratch;

fn folder(name: &str) -> Scratch {
    let folder = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-package-{name}-{}", std::process::id())));
    std::fs::create_dir_all(&*folder).unwrap();
    folder
}

#[test]
fn a_package_is_one_plain_file_that_begins_like_one() {
    let place = folder("file");
    let at = |name: &str| place.join(name).display().to_string();
    std::fs::write(place.join("tool.webc"), b"\0webc003 and more").unwrap();
    std::fs::write(place.join("netrc.webc"), "machine example.org password x").unwrap();
    std::fs::create_dir_all(place.join("folder.webc")).unwrap();
    let read = |text: &str| Package::read(text, FromRegistry::Open);
    let whole = std::path::absolute(place.join("tool.webc")).unwrap().display().to_string();
    assert_eq!(read(&at("tool.webc")), Ok(Package::File(whole.clone())));
    assert_eq!(read(&format!("file:{}", at("tool.webc"))), Ok(Package::File(whole)));
    for other in ["netrc.webc", "folder.webc", "missing.webc"] {
        assert!(read(&at(other)).unwrap_err().contains(other), "{other}");
    }
}

#[test]
fn an_address_and_a_text_with_a_line_break_are_no_package() {
    for bad in ["https://example.org/x.webc", "http://example.org/x", "file:https://example.org/x.webc", "a/b\nengine=wasmer:v8", "./x.webc\0"] {
        for registry in [FromRegistry::Open, FromRegistry::Closed] {
            let why = Package::read(bad, registry).unwrap_err();
            assert!(why.starts_with("--use ") && !why.contains('\n'), "{why}");
        }
    }
}

#[test]
fn a_name_of_the_registry_needs_the_owner_of_the_machine() {
    for name in ["python/python", "wasmer/bash@1.0.26", "python"] {
        assert_eq!(Package::read(name, FromRegistry::Open), Ok(Package::Registry(name.to_string())), "{name}");
        assert!(Package::read(name, FromRegistry::Closed).unwrap_err().contains("AZCI_BASE_REGISTRY=1"), "{name}");
        assert!(Package::Registry(name.to_string()).checked(FromRegistry::Closed).is_err(), "a job that was made before the owner closed it");
    }
    for bad in ["--volume=/:/x", "a/b/c", "a/../b", "a b/c", "a/", "a/b@", "a/b@-x"] {
        assert!(Package::read(bad, FromRegistry::Open).is_err(), "{bad}");
    }
    assert!(Package::File("tool.webc".to_string()).checked(FromRegistry::Open).is_err());
}

#[test]
fn a_package_stands_for_the_tool_of_its_name() {
    for (package, tool) in [(Package::File("/home/me/gh.webc".to_string()), "gh"), (Package::Registry("python/python@3.12".to_string()), "python"), (Package::Registry("jq".to_string()), "jq")] {
        assert_eq!(package.tool(), Some(tool));
    }
}

#[test]
fn a_job_for_another_machine_has_no_package() {
    assert_eq!(only_here(&[]), Ok(()));
    assert!(only_here(&[Package::File("/home/me/gh.webc".to_string())]).unwrap_err().contains("--tool"));
}

/// A name of the registry is refused on a machine whose owner did not open it, so a page that shows one shows a call that fails.
#[test]
fn no_page_of_azci_shows_a_package_that_is_refused() {
    let doc = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../doc");
    let mut pages: Vec<_> = std::fs::read_dir(doc.join("docs_pages/ci")).unwrap().map(|entry| entry.unwrap().path()).collect();
    pages.push(doc.join("ci_docs/docs.md"));
    let mut shown = 0;
    for page in pages.iter().filter(|page| page.extension().is_some_and(|end| end == "md")) {
        let text = std::fs::read_to_string(page).unwrap();
        for named in text.split("azci run --use ").skip(1).filter_map(|rest| rest.split_whitespace().next()) {
            assert!(!is_a_name(named), "{}: --use {named} is refused", page.display());
            shown += 1;
        }
    }
    assert!(shown > 0, "no page shows --use any more: this test looks at nothing");
}
