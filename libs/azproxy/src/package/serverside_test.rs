use super::*;

fn run(framework: &Framework, files: &[(&str, &str)]) -> Vec<Decision> {
    let mut functions = Vec::new();
    let mut hooks = Vec::new();
    for (path, text) in files {
        functions.extend(functions_of(path, text.as_bytes(), Limits::default()));
        hooks.extend(hooks_of(text.as_bytes()));
    }
    decide(framework, &functions, &hooks)
}

fn place(decisions: &[Decision], name: &str) -> (Place, String) {
    let found = decisions.iter().find(|decision| decision.function == name).unwrap_or_else(|| panic!("{name} in {decisions:?}"));
    (found.place, found.rule.clone())
}

const THEME: &str = r#"<?php
function mytheme_card($post) {
    echo '<h2>' . esc_html(get_the_title($post)) . '</h2>';
    return sprintf('<a href="%s">%s</a>', esc_url(get_permalink($post)), __('Read'));
}
function mytheme_list() {
    global $wpdb;
    $rows = $wpdb->get_results($wpdb->prepare('SELECT ID FROM wp_posts WHERE post_status = %s', 'publish'));
    foreach ($rows as $row) { mytheme_card($row); }
}
function mytheme_contact() {
    wp_mail('owner@example.test', 'Contact', 'Hello');
}
function mytheme_footer() {
    mytheme_contact();
}
function mytheme_ajax_vote() {
    return 1;
}
add_action('wp_ajax_mytheme_vote', 'mytheme_ajax_vote');
function mytheme_header() {
    do_action('mytheme_after_header');
}
add_action('mytheme_after_header', 'mytheme_contact');
function mytheme_save_profile($id) {
    global $wpdb;
    $wpdb->update('wp_usermeta', array('meta_value' => 1), array('user_id' => $id));
}
function mytheme_unknown() {
    return some_plugin_function();
}
class Mytheme_Secrets {
    public function key() { return AUTH_KEY; }
    public function cart() { return $_SESSION['cart']; }
    public function pure($a) { return strtoupper(trim($a)); }
}
"#;

#[test]
fn wordpress_functions_are_placed_by_the_rule_set_then_the_generic_rules() {
    let decisions = run(&Framework::WordPress, &[("wp-content/themes/my/functions.php", THEME)]);
    assert_eq!(place(&decisions, "mytheme_card").0, Place::Client, "template tags and escaping run in the client");
    assert_eq!(place(&decisions, "mytheme_list").0, Place::Client, "reads go through the relay's allowlist");
    assert_eq!(place(&decisions, "mytheme_contact"), (Place::Server, "wordpress: wp_mail".to_string()));
    assert_eq!(place(&decisions, "mytheme_footer"), (Place::Server, "calls a server function: mytheme_contact".to_string()));
    assert_eq!(place(&decisions, "mytheme_ajax_vote"), (Place::Server, "wordpress: the callback of the hook wp_ajax_mytheme_vote".to_string()));
    assert_eq!(place(&decisions, "mytheme_header"), (Place::Server, "dispatches the hook mytheme_after_header to a server function: mytheme_contact".to_string()));
    assert_eq!(place(&decisions, "mytheme_save_profile"), (Place::Server, "writes the table wp_usermeta".to_string()));
    assert_eq!(place(&decisions, "mytheme_unknown"), (Place::Server, "unknown call: some_plugin_function".to_string()), "unsure is server");
    assert_eq!(place(&decisions, "Mytheme_Secrets::key"), (Place::Server, "reads AUTH_KEY".to_string()));
    assert_eq!(place(&decisions, "Mytheme_Secrets::cart"), (Place::Server, "reads $_SESSION".to_string()));
    assert_eq!(place(&decisions, "Mytheme_Secrets::pure").0, Place::Client);
    assert_eq!(place(&decisions, "{main}").0, Place::Client, "the file body only ties hooks");
}

#[test]
fn code_without_a_rule_set_uses_the_generic_rules_and_server_when_unsure() {
    let code = "<?php\nfunction login($u, $p) { return password_verify($p, $u['hash']); }\nfunction upload() { move_uploaded_file($_FILES['f']['tmp_name'], '/x'); }\nfunction shout($s) { return strtoupper($s) . '!'; }\nfunction fetch() { return file_get_contents('https://example.test/'); }\nfunction store($db, $id) { $db->query(\"UPDATE users SET name = 'x' WHERE id = 1\"); }\nfunction render() { return twig_render('a'); }\n";
    let decisions = run(&Framework::RawPhp, &[("index.php", code)]);
    assert_eq!(place(&decisions, "login"), (Place::Server, "call: password_verify".to_string()));
    assert_eq!(place(&decisions, "upload"), (Place::Server, "call: move_uploaded_file".to_string()));
    assert_eq!(place(&decisions, "shout").0, Place::Client);
    assert_eq!(place(&decisions, "fetch"), (Place::Server, "call: file_get_contents".to_string()));
    assert_eq!(place(&decisions, "store"), (Place::Server, "writes a user, session or auth table".to_string()));
    assert_eq!(place(&decisions, "render"), (Place::Server, "unknown call: twig_render".to_string()));
    assert!(server_route(&Framework::RawPhp, "/wp-admin/").is_none());
}

#[test]
fn the_wordpress_routes_stay_on_the_server() {
    for path in ["/wp-admin/", "/wp-admin/post.php", "/wp-login.php", "/wp-cron.php", "/xmlrpc.php", "/wp-json/wp/v2/posts"] {
        assert!(server_route(&Framework::WordPress, path).is_some(), "{path}");
    }
    for path in ["/", "/2026/12/hello-world/", "/wp-content/themes/a/style.css", "/wp-login.php.bak"] {
        assert!(server_route(&Framework::WordPress, path).is_none(), "{path}");
    }
}

#[test]
fn the_same_input_gives_the_same_decisions_in_any_file_order() {
    let a = ("a.php", "<?php\nfunction a1() { b1(); }\nfunction a2() { return trim('x'); }\n");
    let b = ("b.php", "<?php\nfunction b1() { c1(); }\n");
    let c = ("c.php", "<?php\nfunction c1() { mail('a', 'b', 'c'); }\n");
    let first = run(&Framework::RawPhp, &[a, b, c]);
    let second = run(&Framework::RawPhp, &[c, b, a]);
    let mut left: Vec<(String, Place, String)> = first.into_iter().map(|decision| (decision.function, decision.place, decision.rule)).collect();
    let mut right: Vec<(String, Place, String)> = second.into_iter().map(|decision| (decision.function, decision.place, decision.rule)).collect();
    left.sort();
    right.sort();
    assert_eq!(left, right);
    assert!(left.iter().any(|(name, place, _)| name == "a1" && *place == Place::Server), "a1 calls b1 calls c1 calls mail");
    assert!(left.iter().any(|(name, place, _)| name == "a2" && *place == Place::Client));
}

#[test]
fn a_capped_scan_and_hostile_text_keep_functions_on_the_server_and_never_panic() {
    let many: String = (0..50).map(|number| format!("function f{number}() {{ g{number}(); }}\n")).collect();
    let functions = functions_of("x.php", format!("<?php\n{many}").as_bytes(), Limits { max_functions: 10, max_calls_per_function: 4_096 });
    assert_eq!(functions.len(), 10);
    assert!(functions[0].capped);
    let decisions = decide(&Framework::RawPhp, &functions, &[]);
    assert_eq!(place(&decisions, "{main}"), (Place::Server, "over a cap of the scan".to_string()));
    for text in ["<?php function", "<?php function f(", "<?php function f() {", "<?php }}}} class", "<?php class { function", "<?php add_action(", "<?php add_action('a',"] {
        let _ = decide(&Framework::WordPress, &functions_of("h.php", text.as_bytes(), Limits::default()), &hooks_of(text.as_bytes()));
    }
}
