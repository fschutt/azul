use super::{is_plain, way_of, Way};

#[test]
fn only_a_name_that_no_shell_reads_stands_in_a_line() {
    for name in ["/srv/app/app.db", "/srv/Übung/büro_2.db", "a-b+c=d,e:f@g"] {
        assert_eq!(way_of(name), Way::Line, "{name}");
    }
    let read_by_a_shell = [
        "/srv/$(touch x).db", "/srv/`id`.db", "/srv/a;b.db", "/srv/a b.db", "/srv/a'b.db", "/srv/a\"b.db", "/srv/a&b.db", "/srv/a|b.db", "/srv/a>b.db",
        "/srv/a\\b.db", "/srv/*.db", "/srv/a?.db", "/srv/a#b.db", "/srv/{a,b}.db", "/srv/!1.db", "~root/a.db", "/srv/a%b.db",
    ];
    for name in read_by_a_shell {
        assert!(!is_plain(name), "{name}");
        assert_eq!(way_of(name), Way::JobFile, "{name}");
    }
    for name in ["", " ", "# x", "/srv/a\nb.db", "/srv/a\rb.db", "/srv/\u{1b}[2Ja.db", "/srv/\u{202e}bd.a", "/srv/a\u{fffd}.db"] {
        assert_eq!(way_of(name), Way::Rename, "{name:?}");
    }
}
