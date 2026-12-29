// Whether the generated bindings fit the api.json of this checkout. Included by build.rs; its tests are in tests/build_codegen_made_from.rs.
//
// `azul-doc codegen` writes `inputs.json` beside the bindings, with the SHA-256 of the api.json that it read. Bindings of another api.json compile
// for minutes and then end in errors about sizes (E0512), or not at all, so the build script looks first.

/// The api.json that the bindings in a folder were made from.
#[derive(Debug, PartialEq, Eq)]
enum MadeFrom {
    /// The one of this checkout.
    ThisApi,
    AnotherApi,
    /// The folder does not say it, and why.
    NotSaid(String),
}

/// `list` is the text of `inputs.json`, `digest` the SHA-256 of the api.json of this checkout as hex digits.
fn made_from(list: Result<String, String>, digest: &str) -> MadeFrom {
    let list = match list {
        Ok(list) => list,
        Err(why) => return MadeFrom::NotSaid(format!("inputs.json: {why}")),
    };
    // each input is `"path": "api.json", "bytes": N, "sha256": "HEX"`, in this order
    let made = list
        .split_once("\"api.json\"")
        .and_then(|(_, rest)| rest.split('}').next())
        .and_then(|entry| entry.split_once("\"sha256\""))
        .and_then(|(_, rest)| rest.split('"').nth(1))
        .filter(|made| made.len() == 64 && made.chars().all(|c| c.is_ascii_hexdigit()));
    match made {
        Some(made) if made == digest => MadeFrom::ThisApi,
        Some(_) => MadeFrom::AnotherApi,
        None => MadeFrom::NotSaid("inputs.json names no api.json".to_string()),
    }
}

/// The sentence that stops the build; `None` when the bindings fit. `named` is the folder that `AZ_CODEGEN_DIR` names, when it does.
fn stops_the_build(made: &MadeFrom, folder: &Path, named: Option<&str>) -> Option<String> {
    let fault = match made {
        MadeFrom::ThisApi => return None,
        MadeFrom::AnotherApi => "were made from another api.json than the one of this checkout".to_string(),
        MadeFrom::NotSaid(why) => format!("do not say which api.json they were made from ({why})"),
    };
    let out = named.map_or(String::new(), |folder| format!(" --out {folder}"));
    Some(format!("\nThe generated bindings in {} {fault}. Run: cargo run --release -p azul-doc codegen all{out}\n", folder.display()))
}
