use serde_json::json;

use super::*;

/// A folder of its own for each test, taken away at the end.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let dir = std::env::temp_dir().join(format!("azlin-mesh-requests-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Folder(dir)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn mirror(requests: &Requests, handle: &str, expires: u64) {
    let value = json!({"v": 1, "handle": handle, "name": handle, "code": "123456", "fp": "ab12", "expires": expires});
    write_private(&requests.file(handle, "json"), &serde_json::to_vec(&value).unwrap()).unwrap();
}

#[cfg(unix)]
#[test]
fn a_folder_that_is_made_is_for_this_user_alone() {
    use std::os::unix::fs::PermissionsExt;
    let folder = Folder::new("modes");
    let node = folder.0.join("ci");
    write_private(&node.join("requests").join("laptop.accept"), b"x").unwrap();
    for made in [node.clone(), node.join("requests")] {
        assert_eq!(fs::metadata(&made).unwrap().permissions().mode() & 0o777, 0o700, "{}", made.display());
    }
}

#[test]
fn the_open_requests_are_read_the_ended_and_the_broken_ones_are_not() {
    let folder = Folder::new("open");
    let requests = Requests::of_mesh(&folder.0);
    assert!(requests.open(100).is_empty(), "no folder yet");
    mirror(&requests, "laptop", 300);
    mirror(&requests, "pc", 200);
    mirror(&requests, "old", 50);
    fs::write(requests.file("broken", "json"), "{not json").unwrap();
    fs::write(requests.file("big", "json"), vec![b' '; MAX_REQUEST_BYTES + 1]).unwrap();
    let open: Vec<String> = requests.open(100).iter().map(|r| text_of(r, "handle").to_string()).collect();
    assert_eq!(open, ["pc", "laptop"], "the one that ends first first");
    assert!(requests.find("laptop", 100).is_some());
    assert!(requests.find("old", 100).is_none());
    for number in 0..MAX_REQUESTS + 4 {
        mirror(&requests, &format!("m{number}"), 400);
    }
    assert_eq!(requests.open(100).len(), MAX_REQUESTS);
}

#[test]
fn a_decision_goes_to_the_serving_machine_and_its_answer_comes_back_once() {
    let folder = Folder::new("decide");
    let requests = Requests::of_mesh(&folder.0);
    requests.write_result("laptop", &Err("of before".to_string())).unwrap();
    requests.write_decision("lap.top", "accept", "window", "123 456").unwrap_or_else(|why| panic!("{why}"));
    requests.write_decision("laptop", "accept", "window", "123 456").unwrap();
    assert!(requests.take_result("laptop").is_none(), "the answer of before went with the decision");
    assert_eq!(requests.take_decision("laptop"), Some(("accept", "window".to_string(), "123456".to_string())));
    assert_eq!(requests.take_decision("laptop"), None, "taken once");
    assert_eq!(requests.take_decision("lap-top").map(|d| d.0), Some("accept"), "a dot is a dash in the handle");
    requests.write_result("laptop", &Ok("laptop is in".to_string())).unwrap();
    assert_eq!(requests.take_result("laptop"), Some((true, "laptop is in".to_string())));
    assert_eq!(requests.take_result("laptop"), None);
    assert!(requests.write_decision("laptop", "delete", "window", "").is_err());
}

/// An answer of before that stays would be read as the answer to the new decision.
#[test]
fn no_decision_is_written_while_the_answer_of_before_stays() {
    let folder = Folder::new("before");
    let requests = Requests::of_mesh(&folder.0);
    fs::create_dir_all(requests.file("laptop", "result").join("x")).unwrap();
    let why = requests.write_decision("laptop", "accept", "window", "123 456").unwrap_err();
    assert!(why.starts_with("the answer of before is still there"), "{why}");
    assert_eq!(requests.take_decision("laptop"), None);
}

/// Every way from a handle to a file ends in the folder of the requests, whoever calls it.
#[test]
fn a_handle_with_steps_in_it_stays_in_the_folder_of_the_requests() {
    let folder = Folder::new("steps");
    let requests = Requests::of_mesh(&folder.0);
    let outside = folder.0.join("laptop.result");
    fs::create_dir_all(requests.dir()).unwrap();
    fs::write(&outside, "ok: not an answer").unwrap();
    assert_eq!(requests.take_result("../laptop"), None);
    assert!(outside.is_file(), "a file beside the folder stays");
    requests.write_result("../laptop", &Ok("in".to_string())).unwrap();
    assert_eq!(fs::read_to_string(&outside).unwrap(), "ok: not an answer");
    for handle in ["../x", "/etc/x", "a/../../x", "..", "x\\y", "pc.home", ""] {
        assert_eq!(requests.file(handle, "json").parent(), Some(requests.dir()), "{handle:?}");
        assert_eq!(requests.file(&handle_of(handle), "json"), requests.file(handle, "json"), "a clean handle stays as it is: {handle:?}");
    }
}

#[test]
fn names_codes_and_folders_are_read_the_way_azci_reads_them() {
    assert_eq!(clean_name("../my pc!"), "my-pc");
    assert_eq!(clean_name("..."), "machine");
    assert_eq!(handle_of("pc.home"), "pc-home");
    assert_eq!(digits_of("12 34-56"), "123456");
    let vars = |pairs: &'static [(&'static str, &'static str)]| move |name: &str| pairs.iter().find(|(k, _)| *k == name).map(|(_, v)| (*v).to_string());
    assert_eq!(mesh_dir_in(&vars(&[("AZCI_MESH_HOME", "/m"), ("HOME", "/h")])).unwrap(), PathBuf::from("/m"));
    assert_eq!(mesh_dir_in(&vars(&[("AZCI_HOME", "/a"), ("HOME", "/h")])).unwrap(), PathBuf::from("/a/node"));
    assert_eq!(mesh_dir_in(&vars(&[("HOME", "/h")])).unwrap(), PathBuf::from("/h/.azlin/ci"));
    assert!(mesh_dir_in(&vars(&[])).is_err());
}
