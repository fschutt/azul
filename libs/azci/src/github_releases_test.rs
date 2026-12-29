use serde_json::{json, Value};

use super::*;
use crate::github_api::tests::{bed, Bed, Got};

fn upload(bed: &Bed, id: &Value, name: &str, body: &[u8]) -> Got {
    bed.ask("POST", &format!("https://uploads.github.com/repos/acme/site/releases/{id}/assets?name={name}"), &[("Authorization", "token ghs_run"), ("Content-Type", "text/plain")], body).unwrap()
}

#[test]
fn a_release_is_a_folder_that_takes_files_and_gives_them_back() {
    let bed = bed("releases");
    assert_eq!(bed.call("GET", "/releases/latest", &Value::Null).status, 404);
    let made = bed.call("POST", "/releases", &json!({"tag_name": "v1/2", "name": "One", "body": "notes"}));
    assert_eq!(made.status, 201);
    let release = made.json();
    assert_eq!((&release["tag_name"], &release["draft"], &release["assets"]), (&json!("v1/2"), &json!(false), &json!([])));
    assert!(made.wrote.unwrap().starts_with("the release v1/2, kept in "));
    let id = &release["id"];
    assert_eq!(release["upload_url"], json!(format!("https://uploads.github.com/repos/Acme/Site/releases/{id}/assets{{?name,label}}")));

    let got = upload(&bed, id, "a%20b.txt", b"hello");
    assert_eq!((got.status, &got.json()["name"], &got.json()["size"], &got.json()["state"]), (201, &json!("a b.txt"), &json!(5), &json!("uploaded")));
    assert_eq!(got.json()["digest"], "sha256:2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824");
    let again = upload(&bed, id, "a%20b.txt", b"other");
    assert_eq!((again.status, &again.json()["errors"][0]["code"]), (422, &json!("already_exists")));
    for bad in ["..%2Fx", "", "%2Fetc%2Fx", ".hidden", "a%00"] {
        assert_eq!(upload(&bed, id, bad, b"x").status, 422, "{bad}");
    }

    let one = &bed.get("/releases/tags/v1/2")["assets"][0];
    let accept = [("Accept", "application/octet-stream")];
    assert_eq!(bed.fetch(one["url"].as_str().unwrap(), &accept), b"hello");
    assert_eq!(bed.fetch(one["browser_download_url"].as_str().unwrap(), &[]), b"hello");
    assert_eq!(bed.fetch("https://github.com/acme/site/releases/latest/download/a%20b.txt", &[]), b"hello");
    assert_eq!(bed.get(&format!("/releases/assets/{}", one["id"]))["name"], "a b.txt");
    assert_eq!(bed.ask("GET", "https://github.com/acme/site/releases/download/v1/2/none", &[], b"").unwrap().status, 404);

    assert_eq!(bed.call("DELETE", &format!("/releases/assets/{}", one["id"]), &Value::Null).status, 204);
    assert_eq!(upload(&bed, id, "a%20b.txt", b"other").status, 201, "a file that was removed is written again");
    assert_eq!(bed.call("DELETE", &format!("/releases/{id}"), &Value::Null).status, 204);
    assert_eq!(bed.get("/releases"), json!([]));
    assert!(std::fs::read_dir(bed.local.folder().join("releases")).unwrap().next().is_none());
}

#[test]
fn a_draft_is_found_by_its_number_only_until_it_is_published() {
    let bed = bed("drafts");
    let id = bed.call("POST", "/releases", &json!({"tag_name": "v1", "draft": true})).json()["id"].clone();
    assert_eq!(bed.call("GET", "/releases/tags/v1", &Value::Null).status, 404);
    assert_eq!(bed.get("/releases").as_array().unwrap().len(), 1);
    assert_eq!(bed.call("PATCH", &format!("/releases/{id}"), &json!({"draft": false, "prerelease": true})).status, 200);
    assert_eq!(bed.get("/releases/tags/v1")["prerelease"], json!(true));
    assert_eq!(bed.call("GET", "/releases/latest", &Value::Null).status, 404, "one before the release is not the latest");
    let twice = bed.call("POST", "/releases", &json!({"tag_name": "v1"}));
    assert_eq!((twice.status, &twice.json()["errors"][0]["code"]), (422, &json!("already_exists")));
    for bad in [json!({}), json!({"tag_name": ""}), json!({"tag_name": "a b"}), json!({"tag_name": "../x"}), json!({"tag_name": "-x"}), json!({"tag_name": 1}), json!({"tag_name": "v2", "draft": "yes"})] {
        assert_eq!(bed.call("POST", "/releases", &bad).status, 422, "{bad}");
    }
    assert_eq!(bed.call("POST", "/releases", &json!({"tag_name": "v3", "target_commitish": "none", "generate_release_notes": true})).status, 201);
}

#[test]
fn a_file_that_is_cut_is_no_file_of_the_release() {
    struct Cut(bool);
    impl Read for Cut {
        fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
            if std::mem::replace(&mut self.0, true) {
                return Err(std::io::Error::other("cut"));
            }
            into[..3].copy_from_slice(b"abc");
            Ok(3)
        }
    }
    let bed = bed("cut");
    let folder = bed.root.join("part");
    assert!(take(&mut Cut(false), &folder).is_err());
    let id = bed.call("POST", "/releases", &json!({"tag_name": "v1"})).json()["id"].clone();
    assert_eq!(upload(&bed, &id, "a", b"").status, 201, "an empty file is one");
    assert_eq!(upload(&bed, &json!(1), "a", b"x").status, 404);
}

#[test]
fn two_files_of_a_release_that_are_one_on_this_disk_are_told_and_the_first_one_stays() {
    let bed = bed("one-place");
    std::fs::write(bed.root.join("asked"), "").unwrap();
    let one = std::fs::symlink_metadata(bed.root.join("ASKED")).is_ok();
    let id = bed.call("POST", "/releases", &json!({"tag_name": "v1"})).json()["id"].clone();
    assert_eq!(upload(&bed, &id, "app.txt", b"first").status, 201);
    let second = upload(&bed, &id, "App.txt", b"second");
    if one {
        let why = second.json()["message"].as_str().unwrap().to_string();
        assert!(second.status == 500 && why.contains("\"app.txt\" and \"App.txt\" cannot both be here"), "{why}");
    } else {
        assert_eq!(second.status, 201);
    }
    assert_eq!(bed.fetch("https://github.com/acme/site/releases/download/v1/app.txt", &[]), b"first");
}
