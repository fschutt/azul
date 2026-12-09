//! The password file of a mailbox for the deliver side of `azdrive`: written by the mailbox script,
//! after the tool accepted the mailbox, owned by `azlin-deliver`, mode 0600, only when that user is
//! there.

use crate::{
    server_files::{mailbox_secret_path, mailbox_secret_snippet},
    stalwart_plan::{mailbox_plan, mailbox_script, mailbox_script_for, Secret},
};

#[test]
fn the_snippet_writes_the_file_for_azlin_deliver_with_mode_0600_and_does_nothing_without_that_user() {
    let snippet = mailbox_secret_snippet("anna@example.org").unwrap();
    assert!(snippet.starts_with("if id -u azlin-deliver >/dev/null 2>&1; then\n"), "{snippet}");
    assert!(snippet.contains("install -m 0600 -o azlin-deliver -g azlin-deliver /dev/stdin '/etc/azlin/mailboxes/anna@example.org.secret'"), "{snippet}");
    assert!(snippet.contains("install -d -m 0755 -o root -g root /etc/azlin"));
    assert!(snippet.contains("install -d -m 0700 -o azlin-deliver -g azlin-deliver /etc/azlin/mailboxes"));
    assert!(snippet.trim_end().ends_with("fi"));
    assert!(snippet.contains("printf '%s' \"$PASSWORD\""), "no newline, and the password comes from the variable");
    assert_eq!(mailbox_secret_path("anna@example.org"), "/etc/azlin/mailboxes/anna@example.org.secret");
}

#[test]
fn an_address_that_could_change_the_script_or_the_path_is_refused() {
    for bad in ["", "anna", "@example.org", "anna@", "a@b@c.org", "a b@example.org", "a;rm@example.org", "$(id)@example.org", "a`id`@example.org", "../x@example.org", "a..b@example.org", ".a@example.org", "a'b@example.org", "a/b@example.org", "ä@example.org"] {
        assert_eq!(mailbox_secret_snippet(bad), None, "{bad:?}");
        assert_eq!(mailbox_script_for("{}\n", bad, None), None, "{bad:?}");
    }
    assert!(mailbox_secret_snippet("anna.b+tag_x-y%z@mail.example.org").is_some());
    let long = format!("{}@example.org", "a".repeat(250));
    assert_eq!(mailbox_secret_snippet(&long), None, "an address over 254 bytes");
}

#[test]
fn the_server_made_password_goes_to_the_file_after_the_tool_accepted_the_mailbox_and_is_printed_once() {
    let plan = mailbox_plan("anna", "d", None);
    let script = mailbox_script_for(&plan, "anna@example.org", None).unwrap();
    let apply = script.find("cli apply --file").unwrap();
    let file = script.find("install -m 0600 -o azlin-deliver").unwrap();
    let print = script.find("echo \"AZ-SECRET=$PASSWORD\"").unwrap();
    let made = script.find("PASSWORD=$(make_secret)").unwrap();
    assert!(made < apply && apply < file && file < print, "made, applied, written, printed: {script}");
    assert!(script.trim_end().ends_with("echo 'AZ-STATE=changed'"));
    assert_eq!(script.matches("AZ-SECRET=").count(), 1);
}

#[test]
fn a_typed_password_is_defined_for_the_file_quoted_and_never_printed() {
    let secret = Secret::new("it's a 'typed' secret; $(not run)");
    let plan = mailbox_plan("anna", "d", Some(&secret));
    let script = mailbox_script_for(&plan, "anna@example.org", Some(&secret)).unwrap();
    assert!(script.contains("PASSWORD='it'\\''s a '\\''typed'\\'' secret; $(not run)'\n"), "{script}");
    let define = script.find("PASSWORD='").unwrap();
    let apply = script.find("cli apply --file").unwrap();
    let file = script.find("install -m 0600 -o azlin-deliver").unwrap();
    assert!(define < apply && apply < file);
    assert!(!script.contains("AZ-SECRET="), "a password the user typed is not printed");
    assert!(!script.contains("make_secret"));
}

#[test]
fn the_script_without_an_address_is_the_one_it_always_was() {
    let plan = mailbox_plan("anna", "d", None);
    let plain = mailbox_script(&plan).unwrap();
    assert!(!plain.contains("install -m 0600"), "no file without an address");
    assert!(plain.contains("cli apply --file \"$TMP/mailbox.ndjson\"\necho \"AZ-SECRET=$PASSWORD\"\necho 'AZ-STATE=changed'\n"));
}
