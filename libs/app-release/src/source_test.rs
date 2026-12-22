//! The addresses of the sources.

use super::*;
use crate::testkit::release;

#[test]
fn a_source_has_an_address_for_the_list_and_one_for_the_files() {
    let ours = Source::new(
        "https://azlin.io/dl/updates/{channel}.json",
        "https://azlin.io/dl/{folder}/{name}",
    );
    let github = Source::new(
        "https://github.com/fschutt/azul/releases/download/app-updates/{channel}.json",
        "https://github.com/fschutt/azul/releases/download/{tag}/{name}",
    );
    let release = release("azwriter", "0.3.0");
    assert_eq!(
        ours.list_url("azwriter", "stable"),
        "https://azlin.io/dl/updates/stable.json"
    );
    assert_eq!(
        ours.file_url("stable", &release, "AzWriter-linux.tar.gz"),
        "https://azlin.io/dl/docs/AzWriter-linux.tar.gz"
    );
    assert_eq!(
        github.file_url("stable", &release, "AzWriter-linux.tar.gz"),
        "https://github.com/fschutt/azul/releases/download/0.3.0/AzWriter-linux.tar.gz"
    );
}

#[test]
fn the_files_of_a_mirror_lie_beside_its_list() {
    let release = release("azwriter", "0.3.0");
    for (list, file) in [
        (
            "https://mirror.example/azlin/{app}/{channel}.json",
            "https://mirror.example/azlin/azwriter/a.tar.gz",
        ),
        (
            "http://127.0.0.1:8731/{channel}.json",
            "http://127.0.0.1:8731/a.tar.gz",
        ),
        (
            "https://mirror.example/list?channel={channel}/x",
            "https://mirror.example/a.tar.gz",
        ),
        ("https://mirror.example", "https://mirror.example/a.tar.gz"),
    ] {
        assert_eq!(
            Source::beside(list).file_url("beta", &release, "a.tar.gz"),
            file,
            "{list}"
        );
    }
    assert_eq!(
        Source::beside(" https://m.example/{app}/{channel}.json ").list_url("azmail", "beta"),
        "https://m.example/azmail/beta.json"
    );
}
