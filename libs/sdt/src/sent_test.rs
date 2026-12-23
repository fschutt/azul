use super::*;

#[test]
fn the_first_page_is_what_a_browser_loads_with_it() {
    let html = r#"<!-- <img src=no1.png> --><LINK REL="shortcut icon" href='/i.ico'><link rel=stylesheet href=./css/a%20b.css?v=1><link rel=canonical href=/no2>
        <script>if (a<b) "<img src=no3.png>"</script><script async src="app.js"></script><img alt="a > b" src="x/../p.png"/><img loading=lazy src=no4.png>
        <img src="https://other.test/no5.png"><img src="//other.test/no6.png"><img src="data:image/png;base64,x"><a href=/no7>a</a><p>1 < 2"#;
    let mut paths: Vec<String> = named(html).into_iter().collect();
    paths.sort_unstable();
    assert_eq!(paths, ["/app.js", "/css/a b.css", "/i.ico", "/p.png"]);
}

#[test]
fn each_file_counts_once_and_code_of_the_server_not_at_all() {
    let files: HashMap<&str, Bytes> = [("/index.html", 100, 40), ("/a.css", 50, 10), ("/b.css", 7, 7), ("/x.php", 1000, 1000)].into_iter().map(|(path, before, after)| (path, Bytes { before, after })).collect();
    let sent = count(&files, Some(b"<link rel=stylesheet href=a.css><link rel=stylesheet href=/a.css><img src=gone.png><img src=/index.html>"));
    assert_eq!(sent, Sent { all: Bytes { before: 157, after: 57 }, page: Some(Bytes { before: 150, after: 50 }) });
    assert_eq!(count(&files, None).page, None);
}

#[test]
fn a_broken_page_is_no_danger() {
    let html = "<img src=\"ä.png\" alt='x'><link rel=icon href=%C3%A4.ico><script src=a.js></script>";
    for (end, _) in html.char_indices() {
        named(&html[..end]);
        named(&html[end..]);
    }
    assert_eq!(named(html).len(), 3);
}
