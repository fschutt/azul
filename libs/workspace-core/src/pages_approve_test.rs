use super::*;

#[test]
fn the_approval_goes_before_the_file_and_the_words_are_the_ones_of_a_terminal() {
    let plan = ApprovePlan { network: "main".to_string(), hosts: vec!["shop.example.org".to_string(), "www.example.org".to_string()], file: "/a b/page.sdt".to_string(), version: 4, later: true };
    assert_eq!(
        plan.commands(),
        [
            "azproxy site approve shop.example.org '/a b/page.sdt' --network main --later",
            "azproxy site approve www.example.org '/a b/page.sdt' --network main --later",
            "azproxy deploy '/a b/page.sdt' --site shop.example.org --percent 100 --network main",
            "azproxy deploy '/a b/page.sdt' --site www.example.org --percent 100 --network main",
        ]
    );
    assert_eq!(plan.approve_args()[0], ["site", "approve", "shop.example.org", "/a b/page.sdt", "--network", "main", "--later"]);
    assert_eq!(plan.deploy_args()[1], ["deploy", "/a b/page.sdt", "--site", "www.example.org", "--percent", "100", "--network", "main"]);
    assert_eq!(plan.deploy_args_to("fra1")[0], ["deploy", "/a b/page.sdt", "--site", "shop.example.org", "--percent", "100", "--proxy", "fra1"]);
    assert!(!ApprovePlan { later: false, ..plan }.commands()[0].contains("--later"));
}
