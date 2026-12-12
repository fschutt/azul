use super::*;

fn not_built(what: &'static str) -> DbError {
    DbError::NotBuilt(ErpError::not_built(what, "L1"))
}

#[test]
fn the_local_database_is_a_database() {
    fn is_a_database<T: ErpDb>() {}
    is_a_database::<LocalDb>();
}

#[test]
fn opening_a_file_says_it_is_not_built_yet() {
    let error = LocalDb::open(Path::new("azerp-test.db"), Registry::empty()).err().expect("not built");
    assert_eq!(error, not_built("LocalDb::open"));
}

#[test]
fn opening_one_in_memory_says_it_is_not_built_yet() {
    let error = LocalDb::in_memory(Registry::empty()).err().expect("not built");
    assert_eq!(error, not_built("LocalDb::in_memory"));
}
