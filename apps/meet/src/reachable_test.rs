//! An address and an id that do not fit each other. The people of the direct calls' tests are made here.

use azul::{iroh::IrohConfig, str::String as AzString};

use super::*;

/// Real endpoint ids: the public keys of the secret keys of 32 bytes 1, 2, 3 and 4.
pub(crate) const ADA: &str = "8a88e3dd7409f195fd52db2d3cba5d72ca6709bf1d94121bf3748801b40f6f5c";
pub(crate) const BEN: &str = "8139770ea87d175f56a35466c34c7ecccb8d8a91b4ee37a25df60f5b8fc9b394";
pub(crate) const CARL: &str = "ed4928c628d1c2c6eae90338905995612959273a5c63f93636c14614ac8737d1";
pub(crate) const DORA: &str = "ca93ac1705187071d67b83c7ff0efe8108e8ec4530575d7726879333dbdabe7c";

/// An endpoint that is not bound (it has no protocol name): it reads addresses, and nothing goes anywhere.
pub(crate) fn no_network() -> IrohEndpoint {
    let endpoint = IrohEndpoint::bind(IrohConfig::create(AzString::from_const_str("")));
    assert!(!endpoint.is_bound());
    endpoint
}

/// The endpoint `id`, at its bare id.
pub(crate) fn at(id: &str) -> Reachable {
    Reachable::in_address(&no_network(), id).expect("a real endpoint id")
}

#[test]
fn an_address_leads_to_the_id_it_names_and_to_no_other() {
    let reader = no_network();
    let ada = at(ADA);
    assert_eq!((ada.id(), ada.address()), (ADA, ADA));
    assert_eq!(Reachable::claimed(&reader, ADA, ADA), Claim::Fits(ada.clone()));
    assert_eq!(Reachable::claimed(&reader, ADA, BEN), Claim::NamesAnother);
    assert_eq!(Reachable::claimed(&reader, "", BEN), Claim::NamesAnother);
    for nobody in ["", "Ada", "192.168.1.1", "endpointada"] {
        assert_eq!(Reachable::claimed(&reader, ADA, nobody), Claim::NamesNobody, "{nobody}");
    }
    assert_eq!(Reachable::claimed(&reader, ADA, BEN).or(ada.clone()), ada);
}

/// Whoever was turned down is not asked about again because somebody writes the id in another way.
#[test]
fn an_id_has_one_form() {
    let reader = no_network();
    for written in [ADA.to_uppercase(), format!(" {ADA}\n"), ADA.to_string()] {
        assert_eq!(Reachable::claimed(&reader, &written, ADA), Claim::Fits(at(ADA)), "{written:?}");
    }
    assert_eq!(Reachable::claimed(&reader, ADA, &format!(" {ADA} ")), Claim::Fits(at(ADA)));
}
