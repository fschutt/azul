//! The allow-list of the Worker (`worker/policy.js`) and the one of the program are two texts of one rule. Both must give the
//! answers of `worker/test/policy_vectors.json`; `worker/test/policy.test.js` is the other half.

use serde_json::Value;

use crate::policy::Policy;

const VECTORS: &str = include_str!("../worker/test/policy_vectors.json");

#[test]
fn the_program_gives_the_answers_of_the_vectors() {
    let vectors: Vec<Value> = serde_json::from_str(VECTORS).unwrap();
    assert!(vectors.len() > 200, "{} vectors", vectors.len());
    let policy = Policy::new();
    let mut signed = 0;
    for vector in &vectors {
        let query = vector["query"].as_str().unwrap();
        match policy.check(query) {
            Ok(checked) => {
                signed += 1;
                assert_eq!(vector["service"].as_str(), Some(checked.service.id()), "{query:?}");
            }
            Err(refusal) => {
                assert_eq!(vector["reason"].as_str(), Some(refusal.reason), "{query:?}");
                assert_eq!(vector["parameter"].as_str(), refusal.parameter.as_deref(), "{query:?}");
            }
        }
    }
    assert!(signed > 20 && signed < vectors.len() - 100, "{signed} of {} are signed", vectors.len());
}
