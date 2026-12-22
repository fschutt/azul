use std::fs;

use super::*;
use crate::scratch::Scratch;

fn image(text: &str) -> Image {
    Image::parse(text).unwrap()
}

#[test]
fn the_name_of_an_image_is_taken_apart() {
    for (text, name, tag, version) in [
        ("python", "python", "", ""),
        ("python:3.12-slim", "python", "3.12-slim", "3.12"),
        ("docker.io/library/python:latest", "python", "latest", ""),
        ("ghcr.io/acme/app:1.2@sha256:00ff", "acme/app", "1.2", "1.2"),
        ("mcr.microsoft.com/devcontainers/base:ubuntu", "devcontainers/base", "ubuntu", ""),
        ("registry.example.org:5000/python", "registry.example.org:5000/python", "", ""),
        ("node:24.", "node", "24.", "24."),
    ] {
        let found = image(text);
        assert_eq!((found.name.as_str(), found.tag.as_str(), found.version()), (name, tag, version), "{text}");
    }
    for bad in ["", "-v", "a b", "a;b", "$IMAGE", "docker.io/", &"a".repeat(300)] {
        assert!(Image::parse(bad).is_err(), "{bad}");
    }
}

#[test]
fn an_image_of_another_registry_is_not_the_image_of_the_table() {
    let table = Table::built_in();
    assert!(table.row(&image("python:3")).is_ok() && table.row(&image("docker.io/python")).is_ok());
    let why = table.row(&image("registry.example.org/python")).unwrap_err();
    assert_eq!(why, "no tools of the store stand in for the image registry.example.org/python (images in azci.json names them)");
    assert!(table.row(&image("postgres:17")).unwrap_err().contains("no PostgreSQL server yet"));
}

#[test]
fn the_table_that_ships_is_whole_and_names_tools_of_the_store() {
    let table = read(BUILT_IN, "docker-images.toml").unwrap();
    assert!(table.rows.len() > 20 && !table.strict_tags);
    let list = Path::new(env!("CARGO_MANIFEST_DIR")).join("../azci-tools/tools.json");
    let list: serde_json::Value = serde_json::from_str(&fs::read_to_string(list).unwrap()).unwrap();
    let version = |tool: &str| list["tools"].as_array().unwrap().iter().find(|row| row["name"] == tool).and_then(|row| row["version"].as_str()).map(str::to_string);
    for row in &table.rows {
        assert_eq!(row.refused.is_empty() && row.command.is_empty(), false, "{:?} runs nothing by itself", row.names);
        assert!(row.refused.is_empty() || row.tools.is_empty(), "{:?}", row.names);
        for tool in &row.tools {
            let there = version(tool).unwrap_or_else(|| panic!("the store has no {tool}"));
            // rustc has the version of the image; cargo and node count in their own numbers
            if !matches!(tool.as_str(), "cargo" | "node" | "curl") {
                assert!(there.starts_with(&row.version) && !row.version.is_empty(), "{tool} is {there}, the table says {}", row.version);
            }
        }
    }
    // a name stands once: the first row wins, and a second one would never be read
    let mut seen = std::collections::BTreeSet::new();
    assert!(table.rows.iter().flat_map(|row| &row.names).all(|name| seen.insert(name)));
}

#[test]
fn another_version_than_the_tag_asks_for_is_told() {
    let table = Table::built_in();
    let note = |text: &str| table.note(table.row(&image(text)).unwrap(), &image(text));
    assert_eq!(note("python:3.11-slim").as_deref(), Some("python:3.11-slim runs as python 3.13"));
    assert_eq!(note("redis:7-alpine").as_deref(), Some("redis:7-alpine runs as wasix-valkey 9"));
    for same in ["python", "python:3", "python:3.13.2", "python:slim", "node:24-bookworm", "ubuntu:24.04", "perl:5.38"] {
        assert_eq!(note(same), None, "{same}");
    }
}

#[test]
fn a_repository_adds_rows_that_name_tools_and_nothing_else() {
    let root = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-docker-table-{}", std::process::id())));
    fs::create_dir_all(root.join(".azci")).unwrap();
    let with = |text: &str| {
        fs::write(root.join(OLD), text).unwrap();
        Table::of(&root)
    };
    let table = with("strict_tags = true\n[[image]]\nmatch = [\"acme/*\", \"python\"]\ntools = [\"git\"]\ncommand = [\"git\"]\n").unwrap();
    assert!(table.strict_tags);
    assert_eq!(table.row(&image("ghcr.io/acme/ci:1")).unwrap().tools, ["git"]);
    assert_eq!(table.row(&image("python")).unwrap().tools, ["git"], "the rows of the repository come first");
    assert_eq!(table.row(&image("node")).unwrap().tools, ["node"]);
    for (bad, says) in [
        ("[[image]]\ntools = [\"git\"]\n", "are not names of images"),
        ("[[image]]\nmatch = [\"a;b\"]\n", "are not names of images"),
        ("[[image]]\nmatch = [\"a\"]\ntools = [\"https://x/y\"]\n", "names of the tool store"),
        ("[[image]]\nmatch = [\"a\"]\nurl = \"x\"\n", "has no url"),
        ("[[image]]\nmatch = [\"a\"]\ncommand = \"x\"\n", "of another kind"),
        ("[[image]]\nmatch = [\"a\"]\nalways = true\n", "always goes with first"),
        ("[[image]]\nmatch = [\"a\"]\nalias = { a = \"b c\" }\n", "two names of programs"),
        ("[[image]]\nmatch = [\"a\"]\nenv = { \"A B\" = \"x\" }\n", ""),
        ("[[image]]\nmatch = [\"a\"]\nrefused = \"x\\ny\"\n", "one line"),
        ("images = 1\n", "images is not known"),
        ("[[image]\n", OLD),
    ] {
        let why = with(bad).unwrap_err();
        assert!(why.contains(says) && why.starts_with(OLD), "{bad}: {why}");
    }
    #[cfg(unix)]
    {
        fs::remove_file(root.join(OLD)).unwrap();
        std::os::unix::fs::symlink("/etc/passwd", root.join(OLD)).unwrap();
        assert_eq!(Table::of(&root).unwrap_err(), format!("{OLD} is not a file"));
    }
}

#[test]
fn azci_json_names_images_and_an_old_table_is_moved_into_it() {
    let root = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-docker-json-{}", std::process::id())));
    fs::create_dir_all(root.join(".azci")).unwrap();
    assert_eq!(Table::moved(&root).unwrap(), None);
    fs::write(root.join(OLD), "[[image]]\nmatch = [\"acme/*\"]\ntools = [\"git\"]\n[[image]]\nmatch = [\"node\"]\ntools = [\"git\"]\nfirst = \"git\"\nalways = true\n").unwrap();
    let old = Table::of(&root).unwrap();
    let text = Table::moved(&root).unwrap().unwrap();
    let said: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(said, serde_json::json!({"images": {"acme/*": ["git"], "node": {"always": true, "first": "git", "tools": ["git"]}}}));
    fs::remove_file(root.join(OLD)).unwrap();
    fs::write(root.join("azci.json"), text.replacen('{', r#"{"version": 1,"#, 1)).unwrap();
    let new = Table::of(&root).unwrap();
    for name in ["acme/ci:2", "node:20", "python"] {
        assert_eq!(old.row(&image(name)).unwrap(), new.row(&image(name)).unwrap(), "{name}");
    }
    // a tag counts, and what fits first decides
    fs::write(root.join("azci.json"), r#"{"version": 1, "images": {"docker.io/library/node:20": ["git", "npm"]}}"#).unwrap();
    let table = Table::of(&root).unwrap();
    assert_eq!(table.row(&image("node:20")).unwrap().tools, ["git", "npm"]);
    assert_eq!(table.row(&image("node:22")).unwrap().tools, ["node"]);
    let shell = crate::docker_run::functions(&table);
    assert!(shell.contains("    node:20) azci_tools='git and npm'") && shell.contains("python:*"), "{shell}");
}
