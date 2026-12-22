use super::*;

#[test]
fn a_line_says_the_tables_of_a_site_or_all_of_them() {
    let known = |names: &[&str]| Tables::Known(names.iter().map(|name| (*name).to_string()).collect());
    for (tables, text) in [(known(&["wp_posts", "wp_options"]), "shop.example.org wp_posts,wp_options\n"), (Tables::Unknown, "shop.example.org all\n")] {
        assert_eq!(line("shop.example.org", &tables), text);
        assert_eq!(parsed(text.trim_end()), Some(("shop.example.org", tables)));
    }
    let many: Vec<String> = (0..=MOST).map(|at| format!("t{at}")).collect();
    for tables in [known(&[]), known(&["a table"]), known(&["a,b"]), known(&["all"]), known(&["äpfel"]), Tables::Known(many)] {
        assert_eq!(line("shop", &tables), "shop all\n", "{tables:?}");
    }
    assert_eq!(parsed("nothing"), None);
}
