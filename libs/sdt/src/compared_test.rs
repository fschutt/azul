use std::fs;

use azul_storage::testing::TempDir;

use super::*;

fn walked(dir: &TempDir, path: &str, text: &str) -> Walked {
    let disk = dir.path().join(path[1..].replace('/', "-"));
    fs::write(&disk, text).unwrap();
    Walked { path: path.to_string(), disk, len: text.len() as u64 }
}

#[test]
fn the_lists_of_angular_and_blazor_name_their_files_below_their_folder() {
    let dir = TempDir::new("sdt-compared");
    let files = [
        walked(&dir, "/shop/ngsw.json", r#"{"index":"/index.html","hashTable":{"/index.html":"0a","/assets/A b.jpg":"1b","/shop/deep/c.png":"3d"}}"#),
        walked(&dir, "/tool/service-worker-assets.js", r#"self.assetsManifest = {"assets":[{"hash":"sha256-x","url":"img\/stra\u00dfe.png"}]};"#),
        walked(&dir, "/ngsw.json.txt", r#"{"/other.html":"2c"}"#),
    ];
    let compared = Compared::of(&files).unwrap();
    for path in ["/shop/index.html", "/shop/assets/a b.JPG", "/shop/deep/c.png", "/tool/img/straße.png"] {
        assert!(compared.holds(path), "{path}");
    }
    for path in ["/index.html", "/tool/index.html", "/shop/b.jpg", "/shop/blog/index.html", "/shop/a b.jpgx", "/shop/xassets/a b.jpg", "/shopping/index.html", "/other.html"] {
        assert!(!compared.holds(path), "{path}");
    }
    assert!(!Compared::default().holds("/index.html"));
}

#[test]
fn a_list_that_is_too_large_to_read_speaks_of_every_file_below_its_folder() {
    let list = Walked { path: "/app/ngsw.json".to_string(), disk: "/not/there".into(), len: LIST_BYTES + 1 };
    let compared = Compared::of(&[list]).unwrap();
    assert!(compared.holds("/app/x.png") && !compared.holds("/x.png"));
}
