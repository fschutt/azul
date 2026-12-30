//! Tests of which address is a file of the forge, and of the rewriting.

use super::*;

fn repo() -> RepoPath {
    RepoPath::new("acme", "shop")
}

fn at(forge: ForgeKind, host: &str, link: &str, use_: FileUse) -> Option<Place> {
    place_of(forge, host, &repo(), link, use_)
}

const UUID: &str = "859c89be-cc27-4d61-ad9b-d222e1a165bc";
const SECRET: &str = "0123456789abcdef0123456789abcdef";

#[test]
fn an_upload_is_found_where_each_forge_keeps_them() {
    use FileUse::{Attachment, Avatar, Release};
    use ForgeKind::{Forgejo, Github, Gitlab};
    let ok = [
        (Github, "github.com", format!("https://github.com/user-attachments/assets/{UUID}"), Attachment),
        (Github, "github.com", String::from("https://github.com/user-attachments/files/12/a%20b.pdf"), Attachment),
        (Github, "github.com", format!("https://github.com/acme/shop/assets/7/{UUID}"), Attachment),
        (Github, "github.com", String::from("https://user-images.githubusercontent.com/1/2-a.png"), Attachment),
        (Github, "github.com", String::from("https://avatars.githubusercontent.com/u/1?v=4"), Avatar),
        (Github, "github.com", String::from("https://github.com/acme/shop/releases/download/v1/a.zip"), Release),
        (Gitlab, "gitlab.com", format!("/uploads/{SECRET}/log.txt"), Attachment),
        (Gitlab, "gitlab.com", format!("https://gitlab.com/acme/shop/uploads/{SECRET}/log.txt"), Attachment),
        (Gitlab, "gitlab.com", format!("https://gitlab.com/-/project/12/uploads/{SECRET}/log.txt"), Attachment),
        (Forgejo, "codeberg.org", format!("/attachments/{UUID}"), Attachment),
        (Forgejo, "codeberg.org", format!("https://codeberg.org/acme/shop/attachments/{UUID}"), Attachment),
        (Forgejo, "codeberg.org", String::from("https://codeberg.org/acme/shop/releases/download/v1/a.zip"), Release),
        (Forgejo, "codeberg.org", String::from("https://codeberg.org/acme/shop/releases/download/release/1.0/a.zip"), Release),
        (Forgejo, "codeberg.org", String::from("https://codeberg.org/acme/shop/releases/download/%40s%2Fp%401/a.zip"), Release),
        (Gitlab, "gitlab.com", String::from("https://gitlab.com/acme/shop/-/releases/go%2Fv1/downloads/a.zip"), Release),
        (Forgejo, "codeberg.org", String::from("https://codeberg.org/avatars/abc"), Avatar),
    ];
    for (forge, host, link, use_) in ok {
        assert!(at(forge, host, &link, use_).is_some(), "{link}");
    }
    assert_eq!(
        at(Gitlab, "gitlab.com", &format!("/uploads/{SECRET}/log.txt"), Attachment),
        at(Gitlab, "gitlab.com", &format!("https://gitlab.com/acme/shop/uploads/{SECRET}/log.txt"), Attachment),
        "the short and the full address are one file"
    );
}

#[test]
fn no_other_address_is_opened_and_the_token_goes_to_its_own_host_only() {
    use FileUse::Attachment;
    let evil = [
        "http://codeberg.org/attachments/859c89be-cc27-4d61-ad9b-d222e1a165bc",
        "https://evil.example/attachments/859c89be-cc27-4d61-ad9b-d222e1a165bc",
        "https://codeberg.org.evil.example/attachments/859c89be-cc27-4d61-ad9b-d222e1a165bc",
        "https://codeberg.org@evil.example/attachments/859c89be-cc27-4d61-ad9b-d222e1a165bc",
        "https://codeberg.org:1/attachments/859c89be-cc27-4d61-ad9b-d222e1a165bc",
        "https://codeberg.org/attachments/../api/v1/user/keys/859c89becc274d61ad9bd222e1a165bc",
        "https://codeberg.org/attachments/%2e%2e%2fapi%2fv1%2fuser",
        "https://codeberg.org/attachments//859c89be-cc27-4d61-ad9b-d222e1a165bc",
        "https://codeberg.org/api/v1/user",
        "https://codeberg.org/user/settings/applications/859c89be-cc27-4d61-ad9b-d222e1a165bc",
        "//evil.example/attachments/859c89be-cc27-4d61-ad9b-d222e1a165bc",
        "https://169.254.169.254/latest/meta-data",
        "https://localhost/attachments/859c89be-cc27-4d61-ad9b-d222e1a165bc",
        "file:///etc/passwd",
        "https://codeberg.org/attachments/859c89be-cc27-4d61-ad9b-d222e1a165bc\r\nHost: x",
    ];
    for link in evil {
        assert_eq!(at(ForgeKind::Forgejo, "codeberg.org", link, Attachment), None, "{link:?}");
    }
    for climbing in ["..%2F..%2F..%2Fapi%2Fv1%2Fuser/x", "%2e%2e/a", "a%5cb/x", "a%2F%2Fb/x", "../x"] {
        let link = format!("https://codeberg.org/acme/shop/releases/download/{climbing}");
        assert_eq!(at(ForgeKind::Forgejo, "codeberg.org", &link, FileUse::Release), None, "{link}");
    }
    let own = at(ForgeKind::Forgejo, "codeberg.org", &format!("/attachments/{UUID}"), Attachment).expect("own");
    assert!(own.signed);
    assert_eq!((own.host.as_str(), own.path.as_str()), ("codeberg.org", &*format!("attachments/{UUID}")));
    for (forge, host, link) in [
        (ForgeKind::Github, "github.com", format!("https://github.com/user-attachments/assets/{UUID}")),
        (ForgeKind::Gitlab, "gitlab.com", format!("/uploads/{SECRET}/a.png")),
    ] {
        assert!(!at(forge, host, &link, Attachment).expect("place").signed, "{link}");
    }
    // A company's own GitHub does not send people to github.com's picture hosts.
    assert_eq!(
        at(ForgeKind::Github, "ghe.corp.example", "https://user-images.githubusercontent.com/1/a.png", Attachment),
        None
    );
}

#[test]
fn a_text_is_changed_at_its_uploads_and_nowhere_else() {
    let text = format!(
        "![ä](/attachments/{UUID}) <https://codeberg.org/attachments/{UUID}>, [b]: /attachments/{UUID}\n\
         \"https://codeberg.org/attachments/{UUID}\". no: x/attachments/{UUID} https://e.example/attachments/{UUID} 🚀"
    );
    let found = uploads_in(ForgeKind::Forgejo, "codeberg.org", &repo(), &text);
    assert_eq!(found.len(), 1, "{found:?}");
    let out = rewrite(ForgeKind::Forgejo, "codeberg.org", &repo(), &text, &|url| {
        assert!(url.starts_with("https://codeberg.org/"));
        Some((String::from("33.ab"), String::from("a b.png")))
    });
    assert_eq!(out.matches("azlin-file:33.ab/a%20b.png").count(), 4, "{out}");
    assert!(out.contains(&format!("no: x/attachments/{UUID} https://e.example/attachments/{UUID} 🚀")));
    assert!(out.contains("a%20b.png>, [b]") && out.contains("a%20b.png\"."), "{out}");
    let same = rewrite(ForgeKind::Forgejo, "codeberg.org", &repo(), &text, &|_| None);
    assert_eq!(same, text);
    assert_eq!(copy_link_id("azlin-file:33.ab/a%20b.png"), Some("33.ab"));
    assert_eq!(copy_link_id("https://x/33.ab"), None);
}

#[test]
fn a_text_full_of_links_is_read_in_one_pass() {
    // A million bytes with an address in every line: this must not take the square of it.
    let line = format!("https://codeberg.org/attachments/{UUID} /uploads/ ");
    let text = line.repeat(1_000_000 / line.len());
    let started = azul_storage::testing::Worked::new();
    assert_eq!(uploads_in(ForgeKind::Forgejo, "codeberg.org", &repo(), &text).len(), 1);
    assert!(started.elapsed().as_secs() < 10);
}

#[test]
fn a_file_name_holds_no_folder_and_is_never_empty() {
    for (raw, name) in [
        ("a.txt", "a.txt"),
        ("../../etc/passwd", "passwd"),
        ("c:\\x\\y.exe", "y.exe"),
        ("", "file"),
        ("..", "file"),
        ("a\nb", "ab"),
    ] {
        assert_eq!(plain_name(raw), name);
    }
    assert_eq!(name_in("https://x.example/a/shot%20%C3%A4.png?x=1"), "shot ä.png");
    assert_eq!(name_in("https://x.example/a/%2e%2e%2fb"), "b");
    assert_eq!(plain_name(&"ä".repeat(400)).len(), 254);
}

#[test]
fn an_address_of_the_own_host_is_known_by_its_name_alone() {
    for own in ["http://gitlab.corp/a", "https://GitLab.corp:443/a", "http://gitlab.corp:8080/a", "/a/b"] {
        assert!(is_on_host("gitlab.corp", own), "{own}");
    }
    for other in ["https://gitlab.corp.evil/a", "https://evil/gitlab.corp", "//gitlab.corp/a", "ftp://gitlab.corp/a"] {
        assert!(!is_on_host("gitlab.corp", other), "{other}");
    }
}
