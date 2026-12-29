use super::*;

fn files(list: &[(&str, &str)]) -> BTreeMap<String, Vec<u8>> {
    list.iter().map(|(path, text)| ((*path).to_string(), text.as_bytes().to_vec())).collect()
}

fn shop() -> BTreeMap<String, Vec<u8>> {
    files(&[
        ("index.php", include_str!("../../fixtures/shop/app/index.php")),
        ("src/money.php", include_str!("../../fixtures/shop/app/src/money.php")),
        ("src/Db.php", include_str!("../../fixtures/shop/app/src/Db.php")),
        ("src/Cart.php", include_str!("../../fixtures/shop/app/src/Cart.php")),
        ("src/Payments.php", include_str!("../../fixtures/shop/app/src/Payments.php")),
        ("src/Checkout.php", include_str!("../../fixtures/shop/app/src/Checkout.php")),
    ])
}

fn secrets() -> Vec<String> {
    vec!["PAY_KEY".to_string(), "PAY_HOOK_KEY".to_string()]
}

#[test]
fn the_function_that_the_page_of_a_shop_calls_is_proposed_and_nothing_behind_it() {
    let found = propose(&shop(), &[], &secrets());
    assert_eq!(found.iter().map(|proposal| proposal.name.as_str()).collect::<Vec<_>>(), ["checkout.begin"], "{found:#?}");
    let row = &found[0].row;
    assert_eq!((&row["code"], &row["input"], &row["who"]), (&json!("Shop\\Checkout::begin"), &json!({ "cart": "str(256)" }), &json!(["user"])));
    assert_eq!(row["output"], json!({ "redirect": "str(1024)", "order_id": "str(1024)" }));
    assert!(row["proposed"].as_str().unwrap().contains("src/Checkout.php"), "{row}");
    // One that is in the list is not proposed again.
    let known: Vec<ServerFunction> = Vec::from([listed("checkout.begin", "Shop\\Checkout", "begin")]);
    assert_eq!(propose(&shop(), &known, &secrets()), []);
}

fn listed(name: &str, class: &str, method: &str) -> ServerFunction {
    ServerFunction {
        name: name.to_string(),
        code: Code::Method { class: class.to_string(), method: method.to_string() },
        who: Vec::new(),
        input: Vec::new(),
        bind: Vec::new(),
        output: Vec::new(),
        reach: Vec::new(),
        hook: None,
        proposed: None,
        env: Vec::new(),
        limits: azlin_sdt::sitemeta_web::FunctionLimits::default(),
    }
}

fn one(code: &str) -> Vec<Proposal> {
    propose(&files(&[("a.php", code)]), &[], &secrets())
}

#[test]
fn each_reason_to_stay_has_its_place() {
    let cases = [
        ("<?php echo f(1);\nfunction f(int $a) {\n  return hash_hmac('md5', $a, getenv('PAY_KEY')); }", "it asks for the secret PAY_KEY (a.php:3)"),
        ("<?php echo f(1); function f($a) { return curl_exec($a); }", "it calls curl_exec (a.php:1)"),
        ("<?php echo f(1); function f($a) { mail('a@b.test', 'x', $a); }", "it calls mail (a.php:1)"),
        ("<?php use Stripe\\StripeClient; echo f(1); function f($a) { return (new StripeClient($a))->x; }", "it uses stripe\\stripeclient (a.php:1)"),
        ("<?php echo f(1); function f($a) { q('INSERT INTO shop_orders (a) VALUES (?)', $a); }", "it writes to the table shop_orders (a.php:1)"),
        ("<?php echo f(1); function f($a) { return g($a); } function g($a) { return mail($a, '', ''); }", "it calls g, and it calls mail (a.php:1)"),
    ];
    for (code, want) in cases {
        let found = one(code);
        assert_eq!(found.iter().map(|proposal| (proposal.name.as_str(), proposal.because.as_str())).collect::<Vec<_>>(), [("f", want)], "{code}");
    }
    for fine in ["<?php echo f(1); function f($a) { return strlen($a); }", "<?php echo f(1); function f($a) { return q('SELECT * FROM orders WHERE id = ?', $a); }", "<?php function f($a) { mail($a, '', ''); }", "<?php echo f(1); function f($a) { return 'insert your order'; }"] {
        assert_eq!(one(fine), [], "{fine}");
    }
}

#[test]
fn what_a_visitor_must_not_choose_is_no_input() {
    let found = one("<?php echo pay(1, 2, 3, 4); function pay(int $map_id, int $user_id, float $totalPrice, ?string $note = null): string { return mail($map_id, $totalPrice, $note); }");
    let row = &found[0].row;
    assert_eq!((&row["input"], &row["bind"], &row["output"]), (&json!({ "map_id": "int", "note": "str(256)?" }), &json!({ "user_id": "token.sub" }), &json!({ "value": "str(256)" })));
    assert!(row["proposed"].as_str().unwrap().contains("a visitor must not choose $totalPrice"), "{row}");
}

#[test]
fn the_hosts_in_the_code_become_its_reach() {
    let found = one("<?php echo f(1); function f($a) { $c = curl_init('https://API.example.com/v1/x?y'); return 'https://' . $a; }");
    assert_eq!(found[0].row["reach"], json!(["https://api.example.com"]));
}
