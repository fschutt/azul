use super::*;

static NEW: &str = "OS=Ubuntu 24.04.3 LTS\nMANAGER=apt\nSYSTEMD=1\nHAVE=\nOURS=0\nMEMORY_KB=8000000\nFREE_KB=40000000\nDATA=0\nLISTENS=0\nCANDIDATE=1:10.11.14-0ubuntu0.24.04.1\nPACKAGE=mariadb-common 1:10.11.14-0ubuntu0.24.04.1\nPACKAGE=mariadb-server 1:10.11.14-0ubuntu0.24.04.1\n";

fn said(text: &str) -> Look {
    Look::parse(&Output { stdout: text.to_string(), ..Output::default() })
}

#[test]
fn a_server_without_a_database_says_what_it_would_get() {
    let look = said(NEW);
    assert_eq!((look.os.as_str(), look.manager.as_str(), look.have.as_deref(), look.ours, look.blocked()), ("Ubuntu 24.04.3 LTS", "apt", None, false, None));
    assert_eq!(look.packages.len(), 2);
    assert_eq!(look.pool_mb(), 976);
}

#[test]
fn what_stands_in_the_way_is_named_before_anything_is_changed() {
    for (from, to, word) in [("SYSTEMD=1", "SYSTEMD=0", "no-systemd"), ("MANAGER=apt", "MANAGER=none", "no-packages"), ("HAVE=", "HAVE=mysql-server-8.0 8.0.44", "not-ours"), ("DATA=0", "DATA=1", "data-left"), ("LISTENS=0", "LISTENS=1", "port"), ("FREE_KB=40000000", "FREE_KB=2000000", "disk")] {
        assert_eq!(said(&NEW.replace(from, to)).blocked(), Some(word));
    }
    // Its own database listens, and a full disk is no reason to refuse a repair.
    let own = NEW.replace("HAVE=", "HAVE=mariadb-server 1:10.11").replace("OURS=0", "OURS=1").replace("LISTENS=0", "LISTENS=1").replace("FREE_KB=40000000", "FREE_KB=2000000");
    assert_eq!(said(&own).blocked(), None);
}

#[test]
fn the_databases_of_a_server_come_with_their_backups() {
    let sha = "0f".repeat(32);
    let text = format!("{NEW}SITE=wp.example.org s_wp_example_org_aabbcc_r2 2048 12 s_wp_example_org_aabbcc s_wp_example_org_aabbcc_r2 ok=0 at=1800000000 file= bytes=0 tables=0 tested=0 why=disk \nBACKUP=wp.example.org 2026-12-20T023000Z.sql.gz 10 {sha}\nBACKUP=wp.example.org 2026-12-21T023000Z.sql.gz 11 {sha}\nSITE=b.example.org s_b_example_org_ddeeff - - - - \nSITE=../x a 1 1 - -\nSITE=c.example.org a;b 1 1 - -\n");
    let look = said(&text);
    assert_eq!(look.sites.iter().map(|own| own.site.as_str()).collect::<Vec<_>>(), ["wp.example.org", "b.example.org"]);
    let own = &look.sites[0];
    assert_eq!((own.before.as_deref(), own.kilobytes, own.tables), (Some("s_wp_example_org_aabbcc"), Some(2048), Some(12)));
    assert_eq!((own.live.as_deref(), look.sites[1].live.as_deref()), (Some("s_wp_example_org_aabbcc_r2"), None));
    assert_eq!(own.backups[0].name, "2026-12-21T023000Z.sql.gz");
    let last = own.last.as_ref().unwrap();
    assert_eq!((last.ok, last.at, last.why.as_str()), (false, 1_800_000_000, "disk"));
    assert_eq!((look.sites[1].last.as_ref(), look.sites[1].tables), (None, None));
}
