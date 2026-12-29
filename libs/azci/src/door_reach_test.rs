use super::*;
use crate::{
    azci_json::tests::{rules, unapproved},
    shell::{commands, Shell},
};

fn command(text: &str) -> Command {
    commands(text, Shell::Bash).remove(0)
}

#[test]
fn a_command_says_which_hosts_it_reaches() {
    for (text, hosts) in [
        ("curl -L https://Example.com/a -o a", Some(vec!["example.com"])),
        ("curl https://a.example/x https://u:p@b.example/y", Some(vec!["a.example", "b.example"])),
        ("curl -H \"Authorization: Bearer $T\" \"$GITHUB_API_URL/repos/$GITHUB_REPOSITORY/releases\"", Some(vec!["api.github.com"])),
        ("curl -L https://github.com/$GITHUB_REPOSITORY/releases/latest/download/a", Some(vec!["api.github.com"])),
        ("curl -L https://github.com/$OTHER/releases/latest/download/a", Some(vec!["github.com"])),
        ("npm ci", Some(vec!["registry.npmjs.org"])),
        ("npm ci --registry https://npm.example.com/", Some(vec!["npm.example.com"])),
        ("curl http://a.example/x", None),
        ("curl https://$HOST/x", None),
        ("curl https://127.0.0.1/x", None),
        ("curl \"$URL\"", None),
        ("ssh host", None),
    ] {
        assert_eq!(hosts_of(&command(text)), hosts.map(|list| list.into_iter().map(str::to_string).collect()), "{text}");
    }
}

#[test]
fn a_call_of_github_is_one_that_goes_nowhere_else() {
    for (text, is) in [
        ("gh release create v1", true),
        ("curl -X POST https://api.github.com/repos/a/b/issues/1/comments -d x", true),
        ("curl -T a https://uploads.github.com/repos/a/b/releases/1/assets?name=a", true),
        ("curl -d x https://api.github.com/x https://evil.example/", false),
        ("curl -d x https://github.com/x", false),
        ("curl -d x \"$URL\"", false),
        ("npm publish", false),
    ] {
        assert_eq!(is_github_call(&command(text), &|| None), is, "{text}");
    }
}

#[test]
fn a_push_to_the_repository_of_the_job_is_answered_and_no_other_one() {
    let own = || Some("acme/site".to_string());
    for (text, is) in [
        ("git push", true),
        ("git push --no-verify", false),
        ("git push \"https://x-access-token:${{ secrets.GITHUB_TOKEN }}@github.com/${{ github.repository }}.git\" HEAD:refs/heads/x", true),
        ("git push origin HEAD:refs/heads/bump", true),
        ("git push --force -u origin bump", true),
        ("git -C docs -c user.name=x push --tags", true),
        ("git push -o ci.skip origin main", true),
        ("git push \"https://x-access-token:$TOKEN@github.com/$GITHUB_REPOSITORY.git\" bump", true),
        ("git push https://github.com/Acme/Site main", true),
        ("git push https://github.com/other/thing main", false),
        ("git push https://gitlab.com/acme/site main", false),
        ("git push upstream main", false),
        ("git push git@github.com:acme/site.git main", false),
        ("git push --mirror origin", false),
        ("git push --repo=https://example.com/x", false),
        ("git commit -m push", false),
        ("git", false),
    ] {
        assert_eq!(is_github_call(&command(text), &own), is, "{text}");
    }
}

#[test]
fn what_is_approved_is_open_and_the_rest_is_named() {
    let file = azci_json::read(r#"{"version": 1, "network": {"jobs": {"ci.yml": {"build": ["*.example.com", "old.example"], "lint": []}}, "redirects": {"old.example": "https://new.example"}}, "secrets": {"may_go_to": {"T": ["registry.npmjs.org"]}}}"#).unwrap();
    let reach = Reach::new(rules(&file, Some(&file)), "ci.yml".to_string());
    for text in ["curl https://a.example.com/x", "curl https://old.example/x", "npm ci", "gh run list", "curl https://api.github.com/x", "curl \"$url\"", "curl https://$HOST/x"] {
        assert!(reach.serves("build", &command(text)), "{text}");
    }
    for text in ["curl http://a.example.com/x", "curl https://127.0.0.1/x", "curl \"$url\" https://evil.example/", "ssh host", "npm ci --registry https://$HOST/"] {
        assert!(!reach.serves("build", &command(text)), "{text}");
        assert!(!Reach::none().serves("build", &command(text)) && !Reach::none().serves("build", &command("curl https://api.github.com/x")));
    }
    // the same words in a job without these hosts, in one that the file does not name, and in a job of the same name in another file
    let elsewhere = Reach::new(rules(&file, Some(&file)), "nightly.yml".to_string());
    for text in ["curl https://a.example.com/x", "curl https://old.example/x"] {
        assert!(!reach.serves("lint", &command(text)) && !reach.serves("test", &command(text)) && !elsewhere.serves("build", &command(text)), "{text}");
    }
    assert!(!Reach::new(unapproved(Some(&file)), "ci.yml".to_string()).serves("build", &command("curl https://a.example.com/x")), "what nobody approved is closed");
    let pip = command("pip install x");
    assert!(!reach.serves("build", &pip));
    assert_eq!(reach.closed("build", &pip), ["pypi.org", "files.pythonhosted.org"]);
}
