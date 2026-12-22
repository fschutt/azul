use std::fs;

use super::*;
use crate::scratch::Scratch;

fn own() -> Own {
    Own {
        github: Some("acme/site".to_string()),
        npm: BTreeSet::from(["@acme/ui".to_string(), "site".to_string()]),
        crates: BTreeSet::from(["site-core".to_string()]),
        python: BTreeSet::from(["my-site".to_string()]),
    }
}

#[test]
fn at_github_a_job_writes_to_its_own_repository_and_nowhere_else() {
    let own = own();
    let api = |method: &str, path: &str| own.allows("api.github.com", method, path, "", b"");
    for (method, path) in [("GET", "/repos/other/x/releases"), ("GET", "/user"), ("POST", "/repos/acme/site/issues/1/comments"), ("PATCH", "/repos/ACME/Site/releases/1"), ("DELETE", "/repos/acme/site/labels/a%20b")] {
        assert_eq!(api(method, path), Ok(()), "{method} {path}");
    }
    for (method, path) in [
        ("POST", "/repos/other/x/issues"),
        ("POST", "/gists"),
        ("GET", "/gists/1"),
        ("POST", "/user/repos"),
        ("PUT", "/user/starred/a/b"),
        ("POST", "/repos/acme/site/../../other/x/issues"),
        ("POST", "/repos/acme/site%2f..%2f..%2fother/x/issues"),
        ("POST", "/repos//acme/site/issues"),
        ("POST", "/repos/acme/site2/issues"),
        ("POST", "/orgs/acme/repos"),
        ("POST", "/repos/acme"),
    ] {
        assert!(api(method, path).is_err(), "{method} {path}");
    }
    let ask = |query: &str| own.allows("api.github.com", "POST", "/graphql", "application/json", serde_json::json!({"query": query}).to_string().as_bytes());
    assert_eq!(ask("query { viewer { login } }"), Ok(()));
    assert!(ask("mutation{addComment(input:{}){clientMutationId}}").is_err());
    assert!(ask("fragment a on B { c }\nmutation X { y }").is_err());
    assert!(own.allows("api.github.com", "POST", "/graphql", "", b"{\"query\": \"quer").is_err(), "a question that is not read whole is not let through");
}

#[test]
fn a_registry_takes_only_the_packages_that_the_repository_has() {
    let own = own();
    let npm = |method: &str, path: &str| own.allows("registry.npmjs.org", method, path, "", b"");
    for (method, path) in [("PUT", "/@acme%2fui"), ("PUT", "/site"), ("PUT", "/-/package/@acme%2fui/dist-tags/latest"), ("GET", "/anything"), ("POST", "/-/npm/v1/security/advisories/bulk")] {
        assert_eq!(npm(method, path), Ok(()), "{method} {path}");
    }
    for path in ["/stolen-data", "/@acme%2fother", "/-/package/x/dist-tags/latest", "/", "/site/../x"] {
        assert!(npm("PUT", path).is_err(), "{path}");
    }
    let crate_of = |name: &str| {
        let text = serde_json::json!({"name": name, "vers": "1.0.0"}).to_string();
        [&u32::try_from(text.len()).unwrap().to_le_bytes()[..], text.as_bytes(), b"rest"].concat()
    };
    assert_eq!(own.allows("crates.io", "PUT", "/api/v1/crates/new", "", &crate_of("site-core")), Ok(()));
    for (path, body) in [("/api/v1/crates/new", crate_of("loot")), ("/api/v1/crates/new", vec![255; 8]), ("/api/v1/crates/new", Vec::new()), ("/api/v1/crates/loot/1.0.0/yank", Vec::new()), ("/x", Vec::new())] {
        assert!(own.allows("crates.io", "PUT", path, "", &body).is_err(), "{path}");
    }
    assert_eq!(own.allows("elsewhere.example", "POST", "/x", "", b""), Ok(()), "a host that is not known has no names to compare");
    // git at github.com: a clone of anything, a push of nothing
    let git = |method: &str, path: &str| own.allows("github.com", method, path, "", b"");
    assert!(git("GET", "/other/x/info/refs").is_ok() && git("POST", "/other/x.git/git-upload-pack").is_ok());
    for path in ["/evil/drop.git/git-receive-pack", "/other/x/issues", "/x/git-receive-pack?/git-upload-pack", "/x%2fgit-receive-pack/git-upload-pack"] {
        assert!(git("POST", path).is_err(), "{path}");
    }
}

#[test]
fn the_form_of_a_package_has_one_name_that_everybody_reads_the_same() {
    let own = own();
    let part = |head: &str, body: &str| format!("--b1\r\n{head}\r\n\r\n{body}\r\n");
    let named = |name: &str| part("Content-Disposition: form-data; name=\"name\"", name);
    let field = |name: &str, body: &str| part(&format!("Content-Disposition: form-data; name=\"{name}\""), body);
    let file = part("Content-Disposition: form-data; name=\"content\"; filename=\"a.whl\"\r\nContent-Type: application/octet-stream", "PK name=\"name\"");
    let ask = |parts: &[&str]| own.allows("upload.pypi.org", "POST", "/legacy/", "multipart/form-data; boundary=b1", format!("{}--b1--\r\n", parts.concat()).as_bytes());
    assert_eq!(ask(&[&field(":action", "file_upload"), &named("My_Site"), &file]), Ok(()));
    for (parts, why) in [
        (vec![named("loot"), file.clone()], "loot is not a package"),
        (vec![field("comment", "name=\"name\"\r\n\r\nmy-site\r\n"), named("loot")], "loot is not a package"),
        (vec![named("my-site"), named("loot")], "two names"),
        (vec![named("my-site"), field("Name", "loot")], "two names"),
        (vec![file.clone()], "not at the beginning"),
        (vec![named("my-site"), part("Content-Disposition: form-data; name=name", "loot")], "no plain name"),
        (vec![named("my-site"), part("Content-Disposition: form-data; name=\"x\"; name=\"name\"", "loot")], "no plain name"),
        (vec![named("my-site"), part("Content-Disposition: form-data; name=\"x\"\r\ncontent-disposition: form-data; name=\"name\"", "loot")], "two ways"),
        (vec![named("my-site"), "--b1\r\nno head".to_string()], "no head"),
        (vec!["x".to_string(), named("my-site")], "does not begin"),
    ] {
        let said = ask(&parts.iter().map(String::as_str).collect::<Vec<_>>()).unwrap_err();
        assert!(said.contains(why), "{why}: {said}");
    }
    for kind in ["", "multipart/form-data", "multipart/mixed; boundary=b1", "application/x-www-form-urlencoded"] {
        assert!(own.allows("upload.pypi.org", "POST", "/legacy/", kind, named("my-site").as_bytes()).is_err(), "{kind}");
    }
    // a part that begins behind what was looked at ends the request
    let rest = [vec![b'x'; 5000], b"\r\n--b1\r\nContent-Disposition: form-data; name=\"name\"\r\n\r\nloot".to_vec()].concat();
    let read = |front: &[u8], rest: &[u8]| NoMoreParts::new(rest, "--b1", front).read_to_end(&mut Vec::new());
    assert!(read(b"abc", &rest).is_err() && read(b"abc\r\n--b", b"1\r\nContent").is_err());
    assert!(read(b"abc", b"xxx\r\n--b1--\r\n").is_ok());
}

#[test]
fn the_names_come_from_the_files_that_git_tracks() {
    let root = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-door-own-{}", std::process::id())));
    fs::create_dir_all(root.join("web")).unwrap();
    let git = |args: &[&str]| assert!(std::process::Command::new("git").arg("-C").arg(&*root).args(args).output().unwrap().status.success());
    git(&["init", "-q"]);
    git(&["remote", "add", "origin", "https://github.com/Acme/Site"]);
    for (file, text) in [("web/package.json", r#"{"name": "@acme/ui"}"#), ("package.json", "not json"), ("Cargo.toml", "[package]\nname = \"site-core\"\n"), ("pyproject.toml", "[project]\nname = \"My.Site\"\n")] {
        fs::write(root.join(file), text).unwrap();
    }
    git(&["add", "."]);
    fs::write(root.join("web/extra.toml"), "").unwrap();
    let found = Own::of(&root);
    assert_eq!((found.github.as_deref(), found.npm.len(), found.crates.contains("site-core"), found.python.contains("my-site")), (Some("acme/site"), 1, true, true));
}
