use super::*;

#[test]
fn a_page_behind_the_site_is_known_by_its_words_and_a_title_is_none() {
    for (path, what) in [
        ("/wp-login.php", Backstage::SignIn), ("/account/sign-in", Backstage::SignIn), ("/users/log_out", Backstage::SignIn), ("/lost-password/", Backstage::SignIn), ("/admin/login", Backstage::SignIn), ("/admin-login.php", Backstage::SignIn),
        ("/wp-admin", Backstage::Work), ("/wp-admin/edit.php", Backstage::Work), ("/WP-Admin/", Backstage::Work), ("/administrator/index.php", Backstage::Work), ("/shop-admin/", Backstage::Work),
        ("/xmlrpc.php", Backstage::Programs), ("/xml-rpc", Backstage::Programs), ("/wp-cron.php", Backstage::Programs), ("/wp-json/wp/v2/posts", Backstage::Programs), ("/blog/wp-json", Backstage::Programs), ("/index.php/wp-json/", Backstage::Programs), ("/api/v1/orders", Backstage::Programs), ("/graphql", Backstage::Programs),
        ("/wp-admin/install.php", Backstage::Setup), ("/core/install.php", Backstage::Setup), ("/installation/index.php", Backstage::Setup), ("/setup/", Backstage::Setup),
    ] {
        assert_eq!(backstage_of(path), Some(what), "{path}");
    }
    for path in ["/", "", "/2026/12/hello-world/", "/wp-administration/", "/how-to-login-to-your-account/", "/product.php", "/feed.json", "/.json", "/authors/ann/"] {
        assert_eq!(backstage_of(path), None, "{path}");
    }
}

#[test]
fn an_address_is_judged_by_its_path_alone() {
    for address in ["https://shop.example.org/wp-admin/install.php", "/wp-admin/install.php?step=1", " https://shop.example.org/install/#top"] {
        assert_eq!(backstage_of_address(address), Some(Backstage::Setup), "{address}");
    }
    assert_eq!(backstage_of_address("https://install.example.org"), None);
    assert_eq!(backstage_of_address("https://admin.example.org/?next=/install.php"), None);
    assert_eq!(backstage_of_address("/wp-login.php?redirect_to=/setup"), Some(Backstage::SignIn));
}
