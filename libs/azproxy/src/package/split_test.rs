use azlin_sdt::sitemeta_web::{Field, FieldKind, FunctionLimits, Who};

use super::*;

fn files(list: &[(&str, &str)]) -> BTreeMap<String, Vec<u8>> {
    list.iter().map(|(path, text)| ((*path).to_string(), text.as_bytes().to_vec())).collect()
}

fn shop() -> BTreeMap<String, Vec<u8>> {
    files(&[
        ("app/index.php", include_str!("../../fixtures/shop/app/index.php")),
        ("app/src/money.php", include_str!("../../fixtures/shop/app/src/money.php")),
        ("app/src/Db.php", include_str!("../../fixtures/shop/app/src/Db.php")),
        ("app/src/Cart.php", include_str!("../../fixtures/shop/app/src/Cart.php")),
        ("app/src/Payments.php", include_str!("../../fixtures/shop/app/src/Payments.php")),
        ("app/src/Checkout.php", include_str!("../../fixtures/shop/app/src/Checkout.php")),
    ])
}

fn function(name: &str, code: &str, input: &[(&str, &str)]) -> ServerFunction {
    ServerFunction {
        name: name.to_string(),
        code: code.split_once("::").map_or_else(|| Code::Function(code.to_string()), |(class, method)| Code::Method { class: class.to_string(), method: method.to_string() }),
        who: vec![Who::User],
        input: input
            .iter()
            .map(|(name, kind)| {
                let (kind, optional) = FieldKind::parse(kind).unwrap();
                Field { name: (*name).to_string(), kind, optional }
            })
            .collect(),
        bind: Vec::new(),
        output: Vec::new(),
        reach: Vec::new(),
        hook: None,
        proposed: None,
        env: Vec::new(),
        limits: FunctionLimits::default(),
    }
}

fn checkout() -> Vec<ServerFunction> {
    let mut paid = function("checkout.paid", "Shop\\Checkout::paid", &[]);
    paid.hook = Some(vec!["Pay-Signature".to_string()]);
    vec![function("checkout.begin", "Shop\\Checkout::begin", &[("cart", "str(32)")]), paid]
}

fn text(split: &Split, path: &str) -> String {
    String::from_utf8(split.browser[path].clone()).unwrap()
}

fn problems(split: &Split) -> String {
    split.problems.iter().map(|problem| format!("{problem}\n")).collect()
}

#[test]
fn the_shop_falls_into_two_halves() {
    let split = split(&shop(), &checkout(), &["PAY_KEY".to_string(), "PAY_HOOK_KEY".to_string()], true);
    assert_eq!(problems(&split), "");
    let checkout = text(&split, "app/src/Checkout.php");
    assert!(checkout.contains("public static function begin(string $cart): array\n    { return \\Azl\\call('checkout.begin', ['cart' => $cart]); }"), "{checkout}");
    // What only the server function called is empty, and so is the webhook.
    assert!(checkout.contains("{ throw new \\Error('Shop\\\\Checkout::sum runs on the server only'); }"), "{checkout}");
    for word in ["INSERT", "UPDATE", "rowCount", "signature'", "array_sum"] {
        assert!(!checkout.contains(word), "{word}: {checkout}");
    }
    // The page is as it was, and what it shows a price with comes along.
    assert_eq!(split.browser["app/index.php"], shop()["app/index.php"]);
    assert!(split.browser.contains_key("app/src/money.php") && split.browser.contains_key("app/src/Cart.php"));
}

#[test]
fn a_file_that_only_server_functions_use_stays_and_so_does_its_include() {
    let split = split(&shop(), &checkout(), &["PAY_KEY".to_string()], true);
    assert!(!split.browser.contains_key("app/src/Payments.php"), "{:?}", split.browser.keys());
    let checkout = text(&split, "app/src/Checkout.php");
    assert!(!checkout.contains("Payments.php") && checkout.contains("require_once __DIR__ . '/Cart.php';") == split.browser.contains_key("app/src/Cart.php"), "{checkout}");
    // A page that uses the file itself brings it along, and then its secret is found.
    let mut site = shop();
    site.insert("app/pay.php".to_string(), b"<?php require __DIR__ . '/src/Payments.php'; echo Shop\\Payments::start(1, 1);".to_vec());
    let found = problems(&super::split(&site, &self::checkout(), &["PAY_KEY".to_string()], true));
    assert!(found.contains("app/src/Payments.php:14: it asks for PAY_KEY"), "{found}");
}

#[test]
fn the_server_loads_what_the_functions_need_and_no_page() {
    let split = split(&shop(), &checkout(), &[], true);
    let boot = &split.boot;
    assert!(boot.starts_with("<?php\n"));
    assert!(boot.contains("require_once $root . '/app/src/Checkout.php';"), "{boot}");
    assert!(!boot.contains("index.php"), "{boot}");
    // Checkout.php includes the others itself.
    assert!(!boot.contains("Payments.php"), "{boot}");
}

#[test]
fn what_a_function_uses_without_an_include_is_loaded_before_it() {
    let site = files(&[
        ("index.php", "<?php require 'a.php'; require 'base.php'; require 'util.php'; echo total(1);"),
        ("a.php", "<?php class Total extends Base { static function of(int $id): int { return twice($id); } }\nfunction total(int $id): int { return Total::of($id); }"),
        ("base.php", "<?php abstract class Base {}"),
        ("util.php", "<?php function twice(int $n): int { return 2 * $n; }"),
    ]);
    let split = split(&site, &[function("total", "total", &[("id", "int")])], &[], false);
    assert_eq!(problems(&split), "");
    let place = |name: &str| split.boot.find(name).unwrap_or_else(|| panic!("{name}: {}", split.boot));
    assert!(place("/base.php") < place("/a.php") && place("/util.php") < place("/a.php"));
    assert!(split.browser.is_empty(), "no page runs in the browser");
}

#[test]
fn composer_and_wordpress_load_the_code_their_own_way() {
    let mut site = shop();
    site.insert("app/vendor/autoload.php".to_string(), b"<?php return 1;".to_vec());
    let boot = split(&site, &checkout(), &[], false).boot;
    assert!(boot.find("/app/vendor/autoload.php").unwrap() < boot.find("/app/src/Checkout.php").unwrap(), "{boot}");
    let plugin = files(&[("wp-load.php", "<?php require 'wp-settings.php';"), ("wp-settings.php", "<?php"), ("wp-content/plugins/shop/shop.php", "<?php add_action('init', 'x'); function shop_pay(int $id) { return []; }")]);
    let split = split(&plugin, &[function("shop.pay", "shop_pay", &[("id", "int")])], &[], false);
    assert!(split.boot.contains("require_once $root . '/wp-load.php';") && split.problems.is_empty(), "{} {}", split.boot, problems(&split));
}

/// One file and one function; the problem that is named.
fn trouble(code: &str, name: &str, input: &[(&str, &str)]) -> String {
    problems(&split(&files(&[("a.php", code)]), &[function("f", name, input)], &["PAY_KEY".to_string()], true))
}

#[test]
fn a_function_that_cannot_be_called_from_outside_stops_the_package() {
    let cases = [
        ("<?php function g() {}", "f", &[][..], "no PHP file of the site has f"),
        ("<?php function f(int $a, int $user_id) {}", "f", &[("a", "int")], "$user_id, which is neither in input nor in bind"),
        ("<?php function f(int $a) {}", "f", &[("b", "int")], "no parameter $b"),
        ("<?php function f(array &$a) {}", "f", &[("a", "int")], "by reference"),
        ("<?php function f(...$a) {}", "f", &[("a", "int")], "any number"),
        ("<?php class C { function __construct(Db $db) {} function m() {} }", "C::m", &[], "make the method static"),
        ("<?php echo 1; function f() {}", "f", &[], "move the function into a file of its own"),
        ("<html><?php function f() {} ?></html>", "f", &[], "it is a page"),
        ("<?php (new App)->run(); function f() {}", "f", &[], "it runs new"),
    ];
    for (code, name, input, want) in cases {
        let found = trouble(code, name, input);
        assert!(found.contains(want), "{code}: {found}");
    }
    let two = files(&[("a.php", "<?php function f() {}"), ("b.php", "<?php function f() {}")]);
    assert!(problems(&split(&two, &[function("f", "f", &[])], &[], false)).contains("is in a.php and in b.php"));
}

#[test]
fn a_function_with_one_list_or_with_defaults_is_fine() {
    for (code, input, want) in [
        ("<?php function f(array $all) { return 1; } ?>x", &[("a", "int")][..], "\\Azl\\call('f', $all)"),
        ("<?php echo f(1); function f(int $a, ?string $b, $c = [1, 2], int|null $d = null): void { x(); }", &[("a", "int")], " \\Azl\\call('f', ['a' => $a]); "),
        ("<?php echo f(1); function f(int $a) { return 'f(){'; }", &[("a", "int")], "return \\Azl\\call('f', ['a' => $a]);"),
    ] {
        let site = files(&[("page.php", "<?php echo f(2);"), ("a.php", &code.replace("echo f(1);", "").replace(" ?>x", ""))]);
        let split = split(&site, &[function("f", "f", input)], &[], true);
        assert_eq!(problems(&split), "", "{code}");
        assert!(text(&split, "a.php").contains(want), "{}", text(&split, "a.php"));
    }
}

#[test]
fn one_plain_value_is_unpacked_in_the_browser() {
    let mut price = function("price", "price", &[("id", "int")]);
    price.output = vec![Field { name: "value".to_string(), kind: FieldKind::Int, optional: false }];
    let split = split(&files(&[("page.php", "<?php echo price(2);"), ("a.php", "<?php function price(int $id): int { return 7; }")]), &[price], &[], true);
    assert!(text(&split, "a.php").contains("return \\Azl\\call('price', ['id' => $id])['value'];"));
}

#[test]
fn a_secret_or_the_kit_of_a_payment_company_does_not_reach_the_browser() {
    let page = |code: &str| problems(&split(&files(&[("page.php", code), ("a.php", "<?php function f() {}")]), &[function("f", "f", &[])], &["PAY_KEY".to_string()], true));
    assert!(page("<?php echo strlen(getenv('PAY_KEY'));").contains("page.php:1: it asks for PAY_KEY"));
    assert!(page("<?php echo $_ENV[\"PAY_KEY\"];").contains("PAY_KEY"));
    assert!(page("<?php\nuse Stripe\\StripeClient;\n$s = new StripeClient(x());").contains("it uses stripe\\stripeclient"));
    assert!(page("<?php \\Stripe\\Stripe::setApiKey(1);").contains("it uses stripe\\stripe"));
    assert!(page("<?php $m = new PHPMailer(true);").contains("phpmailer"));
    // An import that nothing uses any more loads nothing.
    assert_eq!(page("<?php\nuse Stripe\\StripeClient;\necho 'Stripe is our partner';"), "");
}

#[test]
fn a_helper_that_a_page_calls_too_stays_whole() {
    let site = files(&[
        ("page.php", "<?php require 'a.php'; echo shared(1);"),
        ("a.php", "<?php function f(int $a) { return shared($a) + own($a); }\nfunction shared($n) { return $n; }\nfunction own($n) { return deeper($n); }\nfunction deeper($n) { return $n * 3; }"),
    ]);
    let split = split(&site, &[function("f", "f", &[("a", "int")])], &[], true);
    let a = text(&split, "a.php");
    assert!(a.contains("function shared($n) { return $n; }"), "{a}");
    assert!(!a.contains("deeper($n);") && !a.contains("* 3"), "{a}");
}

#[test]
fn odd_files_are_no_panic() {
    for code in ["", "<?php", "<?php function", "<?php function f(", "<?php function f($a {", "<?php class", "<?php class A {", "<?php use A\\{", "<?php namespace", "<?php function f() { }}}}", "<?php '", "\u{feff}<?php function f() {}", "<?php \\", "<?php new", "<?php ::x( use"] {
        let _ = trouble(code, "f", &[("a", "int")]);
    }
}
