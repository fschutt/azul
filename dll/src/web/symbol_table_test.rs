use std::collections::HashMap;

use super::*;

fn api(shards: bool) -> ApiClasses {
    let mut by_name = HashMap::new();
    by_name.insert("AzApp_create".to_string(), ApiFnClass::Framework);
    by_name.insert("AzApp_run".to_string(), ApiFnClass::ServerEntryPoint);
    by_name.insert("AzDom_patch".to_string(), ApiFnClass::ReplaceWithDomPatcher);
    ApiClasses { by_name, shards }
}

#[test]
fn the_framework_class_is_a_boundary_import_in_sharded_mode_and_recursable_bundled() {
    assert_eq!(
        classify_for_name("AzApp_create", &api(true)),
        FnClass::BoundaryImport
    );
    assert_eq!(
        classify_for_name("AzApp_create", &api(false)),
        FnClass::Recursable
    );
}

#[test]
fn the_other_api_classes_do_not_depend_on_the_sharding() {
    for shards in [false, true] {
        let api = api(shards);
        assert_eq!(classify_for_name("AzApp_run", &api), FnClass::NeverLift);
        assert_eq!(classify_for_name("AzDom_patch", &api), FnClass::Leaf);
    }
}

#[test]
fn an_empty_api_is_the_bundled_default() {
    // Empty `ApiClasses::default()` represents the legacy bundled mode.
    let none = ApiClasses::default();
    assert!(none.by_name.is_empty());
    assert!(!none.shards);
}

#[test]
fn the_host_post_of_the_request_queue_is_the_host_request_bridge_in_every_name_form() {
    // `#[no_mangle]` keeps the name; macOS adds one underscore, a v0 or legacy path may lead
    for name in ["__az_host_post", "___az_host_post", "az_host_post"] {
        for shards in [false, true] {
            assert_eq!(classify_for_name(name, &api(shards)), FnClass::HostRequest, "{name}");
        }
    }
    // the request functions around it stay ordinary lifted code: the queue lives in the shared memory
    assert_eq!(classify_for_name("azul_layout::request::complete_erased", &ApiClasses::default()), FnClass::Recursable);
    assert!(!FnClass::HostRequest.is_recursable());
}
